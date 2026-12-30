//! String length checks belong to the operation that could create the string.

use super::string_locale_case::LocaleCase;
use super::{
    BinOp, Diagnostic, FuncBuilder, HirType, ManagedType, NodeId, OpKind, Terminator, TypeKind,
    syntax,
};
use crate::hir::{BlockId, Origin, UnOp, ValueId};
use nts_semantic_schema::GeneratedReason;

const STRING: HirType = HirType::Managed(ManagedType::String);
const LENGTH: HirType = HirType::Int {
    bits: 64,
    signed: true,
};

pub(super) fn an_operator_can_exceed_length(probe: &FuncBuilder<'_>, at: NodeId) -> bool {
    match probe.kind_of(at) {
        Some(syntax::TEMPLATE_EXPRESSION) => true,
        Some(syntax::BINARY_EXPRESSION) if probe.type_of(at) == Some(STRING) => {
            let children = probe.children(at);
            let [left, operator, right] = children.as_slice() else {
                return false;
            };
            if !matches!(
                probe.kind_of(*operator),
                Some(syntax::PLUS_TOKEN | syntax::PLUS_EQUALS_TOKEN)
            ) {
                return false;
            }
            let literal_length = |operand| {
                let operand = probe.through_parentheses(operand);
                matches!(
                    probe.kind_of(operand),
                    Some(syntax::STRING_LITERAL | syntax::NO_SUBSTITUTION_TEMPLATE_LITERAL)
                )
                .then(|| {
                    probe
                        .node(operand)
                        .text
                        .as_ref()
                        .map_or(0, nts_semantic_schema::JsText::utf16_len)
                })
            };
            match (literal_length(*left), literal_length(*right)) {
                (Some(left), Some(right)) => left + right > probe.string_limit().units() as usize,
                _ => true,
            }
        }
        _ => false,
    }
}

/// Whether call `at` can build a string past the limit and throw there: a
/// string method that builds one, a locale case form given a locale (which
/// throws for a malformed tag, naming it), an array's `join`, `JSON.stringify` (its
/// writers carry a refusal to the call, which tests it), a console call that
/// joins its arguments into one line, or a conversion of a value that may be
/// an object, whose printer can answer the refused string to the conversion
/// (an error's `name: message`).
pub(super) fn a_call_can_exceed_length(probe: &FuncBuilder<'_>, at: NodeId) -> bool {
    let Some(site) = probe.invocation(at) else {
        return false;
    };
    if probe.is_json_stringify(site.callee)
        || (probe.console_method(site.callee).is_some() && probe.arguments_of(at).len() > 1)
        || a_conversion_can_exceed_length(probe, at)
        || a_refusing_intrinsic(probe, at)
    {
        return true;
    }
    let Some(member) = site.method_member(probe) else {
        return false;
    };
    let name = probe
        .node(member.key)
        .text
        .as_ref()
        .and_then(|text| text.as_utf8());
    match probe.type_of(member.receiver) {
        Some(STRING) => {
            matches!(name, Some("concat" | "repeat" | "padStart" | "padEnd"))
                || (name.is_some_and(|name| LocaleCase::named(name).is_some())
                    && !probe.arguments_of(at).is_empty())
        }
        Some(HirType::Managed(ManagedType::Array(_))) => name == Some("join"),
        Some(ty @ HirType::Managed(ManagedType::View(_))) => {
            name == Some("join")
                || (name == Some("toString")
                    && probe.arguments_of(at).is_empty()
                    && super::typed_arrays::numeric_view_element(&ty).is_some()
                    && probe
                        .view_member_owner(member.receiver, member.key)
                        .is_none())
        }
        _ => false,
    }
}

/// Whether call `at` names a runtime helper that refuses past the limit, as
/// an `@ntsAbi intrinsic` declaration.
fn a_refusing_intrinsic(probe: &FuncBuilder<'_>, at: NodeId) -> bool {
    probe
        .snapshot
        .call_targets
        .get(&at)
        .and_then(|target| target.callee)
        .filter(|&declaration| {
            probe
                .node(declaration)
                .native
                .as_ref()
                .is_some_and(|native| native.abi.as_deref() == Some("intrinsic"))
        })
        .and_then(|declaration| probe.declared_name(declaration))
        .is_some_and(|name| crate::hir::string_limit::refuses(&name))
}

/// Whether `at` converts a value that may be an object to a string where no
/// concatenation follows to test it: `String(x)` and an error constructor's
/// message (`printed::edges`'s conversion sites). The conversion tests its
/// answer ([`FuncBuilder::printer_text`]).
fn a_conversion_can_exceed_length(probe: &FuncBuilder<'_>, at: NodeId) -> bool {
    super::printed::conversion_inputs(probe, at)
        .into_iter()
        .any(|input| may_be_an_object(probe, input))
}

/// Whether the value at `node` may be an object, as its checker type says.
fn may_be_an_object(probe: &FuncBuilder<'_>, node: NodeId) -> bool {
    let Some(ty) = probe.snapshot.node_types.get(&node) else {
        return true;
    };
    let mut pending = vec![*ty];
    let mut seen = Vec::new();
    while let Some(ty) = pending.pop() {
        if seen.contains(&ty) {
            continue;
        }
        seen.push(ty);
        match probe
            .snapshot
            .types
            .get(ty.0 as usize)
            .map(|record| &record.kind)
        {
            Some(
                TypeKind::Void
                | TypeKind::Undefined
                | TypeKind::Null
                | TypeKind::Never
                | TypeKind::Boolean
                | TypeKind::Number
                | TypeKind::BigInt
                | TypeKind::String
                | TypeKind::Symbol
                | TypeKind::UniqueSymbol
                | TypeKind::Literal(_),
            ) => {}
            Some(TypeKind::Union(members)) => pending.extend(members),
            _ => return true,
        }
    }
    false
}

impl FuncBuilder<'_> {
    /// The longest string the program may build (`Options::string_limit`).
    pub(super) fn string_limit(&self) -> crate::hir::string_limit::StringLimit {
        self.snapshot.string_limit
    }

    pub(super) fn checked_array_join(
        &mut self,
        at: NodeId,
        helper: &str,
        receiver: ValueId,
        separator: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(at);
        let limit = self.push(
            OpKind::ConstInt(i128::from(self.string_limit().units())),
            crate::hir::runtime::STRING_JOIN_LIMIT_TYPE,
            origin.clone(),
        );
        let result = self.runtime_call(helper, vec![receiver, separator, limit], STRING, origin);
        self.guard_refusal(at, result)?;
        Ok(result)
    }

    /// `lhs + rhs`, which throws where the string would pass the limit.
    ///
    /// The concatenation answers null there rather than build the string
    /// ([`crate::hir::string_limit`]), and the test of its answer comes before
    /// anything evaluated after it. Where both sides' lengths are bounded below
    /// the limit there is nothing to test. A chain fused into one copy later
    /// keeps a link's test only where something observable follows it
    /// ([`crate::hir::concat`]).
    pub(super) fn checked_concat(
        &mut self,
        at: NodeId,
        lhs: ValueId,
        rhs: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(at);
        let string = self.push(
            OpKind::Binary {
                op: BinOp::Concat,
                lhs,
                rhs,
            },
            STRING,
            origin,
        );
        if self.string_length_bound(lhs) + self.string_length_bound(rhs)
            > f64::from(self.string_limit().units())
        {
            self.guard_refusal(at, string)?;
        }
        Ok(string)
    }

    /// Throw where `built`, a string-building operation's answer, is the
    /// refusal past the limit.
    pub(super) fn guard_refusal(&mut self, at: NodeId, built: ValueId) -> Result<(), Diagnostic> {
        let origin = self.origin(at);
        let none = self.push(OpKind::RefusedString, STRING, origin.clone());
        let refused = self.length_test(BinOp::Eq, built, none, &origin);
        self.guard_string_length(at, refused)
    }

    fn string_length_bound(&self, value: ValueId) -> f64 {
        crate::hir::memory::storage::string_span_of(&self.values, value)
            .map_or(f64::from(self.string_limit().units()), |span| span.hi)
    }

    pub(super) fn guard_repeat_length(
        &mut self,
        at: NodeId,
        string: ValueId,
        count: ValueId,
    ) -> Result<(), Diagnostic> {
        let origin = self.origin(at);
        let limit = f64::from(self.string_limit().units());
        if let OpKind::ConstFloat(count) = self.values[count.0 as usize].kind {
            let times = count.trunc();
            if times.is_nan() || times <= 0.0 || self.string_length_bound(string) * times <= limit {
                return Ok(());
            }
            let units = self.push(OpKind::Length(string), HirType::NUMBER, origin.clone());
            let allowed = self.push(
                OpKind::ConstFloat((limit / times).floor()),
                HirType::NUMBER,
                origin.clone(),
            );
            let exceeds = self.length_test(BinOp::Gt, units, allowed, &origin);
            return self.guard_string_length(at, exceeds);
        }
        if let OpKind::ConstString(text) = &self.values[string.0 as usize].kind {
            let units = text.utf16_len();
            if units == 0 {
                return Ok(());
            }
            let first_invalid = self.string_limit().units() as usize / units + 1;
            let threshold = self.push(
                OpKind::ConstFloat(f64::from(u32::try_from(first_invalid).unwrap_or(u32::MAX))),
                HirType::NUMBER,
                origin.clone(),
            );
            let exceeds = self.length_test(BinOp::Ge, count, threshold, &origin);
            return self.guard_string_length(at, exceeds);
        }
        let units = self.push(OpKind::Length(string), HirType::NUMBER, origin.clone());
        let times = self.push(
            OpKind::Unary {
                op: UnOp::Trunc,
                operand: count,
            },
            HirType::NUMBER,
            origin.clone(),
        );
        let length = self.push(
            OpKind::Binary {
                op: BinOp::Mul,
                lhs: units,
                rhs: times,
            },
            HirType::NUMBER,
            origin.clone(),
        );
        let limit = self.push(OpKind::ConstFloat(limit), HirType::NUMBER, origin.clone());
        let exceeds = self.length_test(BinOp::Gt, length, limit, &origin);
        self.guard_string_length(at, exceeds)
    }

    pub(super) fn guard_pad_length(
        &mut self,
        at: NodeId,
        target: ValueId,
        pad: ValueId,
    ) -> Result<(), Diagnostic> {
        let origin = self.origin(at);
        let first_invalid = f64::from(self.string_limit().units()) + 1.0;
        if let OpKind::ConstFloat(target) = self.values[target.0 as usize].kind
            && target < first_invalid
        {
            return Ok(());
        }
        let limit = self.push(
            OpKind::ConstFloat(first_invalid),
            HirType::NUMBER,
            origin.clone(),
        );
        let exceeds = self.length_test(BinOp::Ge, target, limit, &origin);
        let check_pad = self.new_block();
        let done = self.new_block();
        self.raise_check(exceeds, check_pad, done);
        self.switch_to(check_pad);
        let units = match crate::hir::memory::storage::string_span_of(&self.values, pad) {
            // String spans have integral bounds no greater than u32::MAX.
            #[allow(clippy::cast_possible_truncation)]
            Some(span) if span.is_singleton() => {
                self.push(OpKind::ConstInt(span.hi as i128), LENGTH, origin.clone())
            }
            _ => self.push(OpKind::Length(pad), LENGTH, origin.clone()),
        };
        let zero = self.push(OpKind::ConstInt(0), LENGTH, origin.clone());
        let fills = self.length_test(BinOp::Gt, units, zero, &origin);
        self.guard_string_length(at, fills)?;
        self.terminate(Terminator::Jump {
            target: done,
            args: Vec::new(),
        });
        self.switch_to(done);
        Ok(())
    }

    fn length_test(&mut self, op: BinOp, lhs: ValueId, rhs: ValueId, origin: &Origin) -> ValueId {
        self.push(
            OpKind::Binary { op, lhs, rhs },
            HirType::Bool,
            origin.clone(),
        )
    }

    /// Branch to the operation's raise path where `cond`, and carry on where
    /// not. The test is the operation's own ([`GeneratedReason::RaiseCheck`]):
    /// cutting the operation from module evaluation cuts it too, and takes
    /// `else_target`.
    fn raise_check(
        &mut self,
        cond: ValueId,
        then_target: crate::hir::BlockId,
        else_target: crate::hir::BlockId,
    ) {
        self.values[cond.0 as usize].origin.generated = Some(GeneratedReason::RaiseCheck);
        self.terminate(Terminator::Branch {
            cond,
            then_target,
            then_args: Vec::new(),
            else_target,
            else_args: Vec::new(),
        });
    }

    /// Throw where `exceeds`, then carry on.
    ///
    /// A guard with no exit frame between it and its function's exit (no
    /// `catch`, `finally` or iterator to close) throws exactly as every other
    /// such guard of the function does, so they share one throwing block: a
    /// guard costs its branch and the block that carries on, where a throw of
    /// its own cost a block and the error's construction at every string the
    /// function builds. A guard under a frame keeps an arm of its own: its
    /// edge carries its own bindings, and its `finally` assigns only on its
    /// arm, never on the path that carries on.
    fn guard_string_length(&mut self, at: NodeId, exceeds: ValueId) -> Result<(), Diagnostic> {
        let done = self.new_block();
        if self.exits.is_empty() {
            let throwing = self.string_length_throw(at)?;
            self.raise_check(exceeds, throwing, done);
        } else {
            let throwing = self.new_block();
            self.raise_check(exceeds, throwing, done);
            self.switch_to(throwing);
            self.lower_arm(|this| {
                this.throw_provided_error(at, "RangeError", "Invalid string length")
            })?;
        }
        self.switch_to(done);
        Ok(())
    }

    /// The function's shared string-length throw, made at the first guard
    /// that needs it.
    fn string_length_throw(&mut self, at: NodeId) -> Result<BlockId, Diagnostic> {
        if let Some(block) = self.string_length_throw {
            return Ok(block);
        }
        let resume = self.current;
        let block = self.new_block();
        self.switch_to(block);
        self.lower_arm(|this| {
            this.throw_provided_error(at, "RangeError", "Invalid string length")
        })?;
        self.switch_to(resume);
        self.string_length_throw = Some(block);
        Ok(block)
    }
}
