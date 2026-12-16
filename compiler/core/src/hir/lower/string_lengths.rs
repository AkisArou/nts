//! String length checks belong to the operation that could create the string.

use super::{
    BinOp, Diagnostic, FuncBuilder, HirType, ManagedType, NodeId, OpKind, Terminator, syntax,
};
use crate::hir::{Origin, UnOp, ValueId};

/// Maximum string length in UTF-16 code units. Matches Node's 64-bit limit.
const MAX_STRING_LENGTH: u32 = 536_870_888;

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
                (Some(left), Some(right)) => left + right > MAX_STRING_LENGTH as usize,
                _ => true,
            }
        }
        _ => false,
    }
}

pub(super) fn a_method_can_exceed_length(probe: &FuncBuilder<'_>, at: NodeId) -> bool {
    let Some(member) = probe
        .invocation(at)
        .and_then(|site| site.method_member(probe))
    else {
        return false;
    };
    let name = probe
        .node(member.key)
        .text
        .as_ref()
        .and_then(|text| text.as_utf8());
    match probe.type_of(member.receiver) {
        Some(STRING) => matches!(name, Some("concat" | "repeat" | "padStart" | "padEnd")),
        Some(HirType::Managed(ManagedType::Array(_) | ManagedType::View(_))) => {
            name == Some("join")
        }
        _ => false,
    }
}

/// The length a concatenation produces, as its later links read it: an exact
/// sum of measured and constant lengths, plus the sides only bounded so far.
#[derive(Clone, Debug)]
pub(super) struct ConcatLength {
    exact: Option<ValueId>,
    measured: Vec<Remeasured>,
}

impl ConcatLength {
    fn exact(units: ValueId) -> Self {
        Self {
            exact: Some(units),
            measured: Vec::new(),
        }
    }
}

/// A side whose length the check bounds, and the pure call that measures it.
#[derive(Clone, Debug)]
struct Remeasured {
    bound: ValueId,
    made: OpKind,
}

impl FuncBuilder<'_> {
    pub(super) fn checked_array_join(
        &mut self,
        at: NodeId,
        helper: &str,
        receiver: ValueId,
        separator: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(at);
        let limit = self.push(
            OpKind::ConstInt(i128::from(MAX_STRING_LENGTH)),
            crate::hir::runtime::STRING_JOIN_LIMIT_TYPE,
            origin.clone(),
        );
        let result = self.runtime_call(
            helper,
            vec![receiver, separator, limit],
            STRING,
            origin.clone(),
        );
        let none = self.push(OpKind::ConstNull, STRING, origin.clone());
        let exceeds = self.length_test(BinOp::Eq, result, none, &origin);
        self.guard_string_length(at, exceeds)?;
        Ok(result)
    }

    /// `lhs + rhs`, checked against the string limit at this link.
    ///
    /// A side a pure helper made with a known bound -- `String(n)`, `s[i]`,
    /// `s.slice(a, b)`, a JSON quote -- is not measured on the way: the check
    /// adds its bound, and only a sum past the limit measures it exactly, on a
    /// cold path, by calling the helper again. So the helper's answer is read
    /// only by this concatenation, and an append that writes it in place
    /// (`nts_str_append_number`) still can.
    pub(super) fn checked_concat(
        &mut self,
        at: NodeId,
        lhs: ValueId,
        rhs: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(at);
        let left = self.concat_length(lhs, &origin);
        let right = self.concat_length(rhs, &origin);
        let length = ConcatLength {
            exact: self.length_sum(left.exact, right.exact, &origin),
            measured: left.measured.into_iter().chain(right.measured).collect(),
        };
        if self.string_length_bound(lhs) + self.string_length_bound(rhs)
            > f64::from(MAX_STRING_LENGTH)
        {
            self.guard_concat_length(at, &length, &origin)?;
        }
        let string = self.push(
            OpKind::Binary {
                op: BinOp::Concat,
                lhs,
                rhs,
            },
            STRING,
            origin,
        );
        // A later concatenation can use the sum even if Stage E elides this copy.
        self.concat_lengths.insert(string, length);
        Ok(string)
    }

    fn guard_concat_length(
        &mut self,
        at: NodeId,
        length: &ConcatLength,
        origin: &Origin,
    ) -> Result<(), Diagnostic> {
        let limit = self.push(
            OpKind::ConstInt(i128::from(MAX_STRING_LENGTH)),
            LENGTH,
            origin.clone(),
        );
        let exact = length
            .exact
            .unwrap_or_else(|| self.push(OpKind::ConstInt(0), LENGTH, origin.clone()));
        if length.measured.is_empty() {
            let exceeds = self.length_test(BinOp::Gt, exact, limit, origin);
            return self.guard_string_length(at, exceeds);
        }
        let mut bounded = exact;
        for side in &length.measured {
            bounded = self
                .length_sum(Some(bounded), Some(side.bound), origin)
                .unwrap_or(bounded);
        }
        let near = self.length_test(BinOp::Gt, bounded, limit, origin);
        let measure = self.new_block();
        let done = self.new_block();
        self.branch_on_string_length(near, measure, done);
        self.switch_to(measure);
        let mut total = exact;
        for side in &length.measured {
            let made = self.push(side.made.clone(), STRING, origin.clone());
            let units = self.push(OpKind::Length(made), LENGTH, origin.clone());
            total = self
                .length_sum(Some(total), Some(units), origin)
                .unwrap_or(total);
        }
        let exceeds = self.length_test(BinOp::Gt, total, limit, origin);
        self.guard_string_length(at, exceeds)?;
        self.terminate(Terminator::Jump {
            target: done,
            args: Vec::new(),
        });
        self.switch_to(done);
        Ok(())
    }

    fn length_sum(
        &mut self,
        left: Option<ValueId>,
        right: Option<ValueId>,
        origin: &Origin,
    ) -> Option<ValueId> {
        match (left, right) {
            (Some(lhs), Some(rhs)) => Some(self.push(
                OpKind::Binary {
                    op: BinOp::Add,
                    lhs,
                    rhs,
                },
                LENGTH,
                origin.clone(),
            )),
            (one, None) | (None, one) => one,
        }
    }

    fn concat_length(&mut self, value: ValueId, origin: &Origin) -> ConcatLength {
        if let Some(length) = self.concat_lengths.get(&value) {
            return length.clone();
        }
        if let Some(span) = crate::hir::memory::storage::string_span_of(&self.values, value)
            && span.is_singleton()
        {
            // String spans have integral bounds no greater than u32::MAX.
            #[allow(clippy::cast_possible_truncation)]
            let units = self.push(OpKind::ConstInt(span.hi as i128), LENGTH, origin.clone());
            return ConcatLength::exact(units);
        }
        if let Some(measured) = self.remeasured(value, origin) {
            return ConcatLength {
                exact: None,
                measured: vec![measured],
            };
        }
        let units = self.push(OpKind::Length(value), LENGTH, origin.clone());
        ConcatLength::exact(units)
    }

    /// A string a pure helper made, whose length a bound covers without
    /// reading it, and which the helper can make again to measure exactly.
    fn remeasured(&mut self, value: ValueId, origin: &Origin) -> Option<Remeasured> {
        let made = self.values.get(value.0 as usize)?.kind.clone();
        let OpKind::Call {
            callee: crate::hir::Callee::External(helper),
            args,
            frame: None,
        } = &made
        else {
            return None;
        };
        let bounded = |hi: f64| {
            // String spans have integral bounds no greater than u32::MAX.
            #[allow(clippy::cast_possible_truncation)]
            OpKind::ConstInt(hi as i128)
        };
        let span =
            crate::hir::memory::storage::string_span_of(&self.values, value).map(|span| span.hi);
        let bound = match (helper.as_str(), args.as_slice(), span) {
            (
                "nts_number_to_string"
                | "nts_bool_to_string"
                | "nts_bigint_to_string"
                | "nts_str_at"
                | "nts_str_char_at"
                | "nts_string_from_code_point",
                _,
                Some(hi),
            ) => self.push(bounded(hi), LENGTH, origin.clone()),
            ("nts_str_slice", [source, ..], _) => {
                self.push(OpKind::Length(*source), LENGTH, origin.clone())
            }
            // Each unit escapes to at most six (`\u001f`), inside two quotes.
            ("nts_json_quote", [source], _) => {
                let units = self.push(OpKind::Length(*source), LENGTH, origin.clone());
                let six = self.push(OpKind::ConstInt(6), LENGTH, origin.clone());
                let escaped = self.push(
                    OpKind::Binary {
                        op: BinOp::Mul,
                        lhs: units,
                        rhs: six,
                    },
                    LENGTH,
                    origin.clone(),
                );
                let quotes = self.push(OpKind::ConstInt(2), LENGTH, origin.clone());
                self.push(
                    OpKind::Binary {
                        op: BinOp::Add,
                        lhs: escaped,
                        rhs: quotes,
                    },
                    LENGTH,
                    origin.clone(),
                )
            }
            _ => return None,
        };
        Some(Remeasured { bound, made })
    }

    fn string_length_bound(&self, value: ValueId) -> f64 {
        crate::hir::memory::storage::string_span_of(&self.values, value)
            .map_or(f64::from(MAX_STRING_LENGTH), |span| span.hi)
    }

    pub(super) fn guard_repeat_length(
        &mut self,
        at: NodeId,
        string: ValueId,
        count: ValueId,
    ) -> Result<(), Diagnostic> {
        let origin = self.origin(at);
        let limit = f64::from(MAX_STRING_LENGTH);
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
            let first_invalid = MAX_STRING_LENGTH as usize / units + 1;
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
        let first_invalid = f64::from(MAX_STRING_LENGTH) + 1.0;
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
        self.branch_on_string_length(exceeds, check_pad, done);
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

    fn branch_on_string_length(
        &mut self,
        cond: ValueId,
        then_target: crate::hir::BlockId,
        else_target: crate::hir::BlockId,
    ) {
        self.terminate(Terminator::Branch {
            cond,
            then_target,
            then_args: Vec::new(),
            else_target,
            else_args: Vec::new(),
        });
    }

    fn guard_string_length(&mut self, at: NodeId, exceeds: ValueId) -> Result<(), Diagnostic> {
        let throwing = self.new_block();
        let done = self.new_block();
        self.branch_on_string_length(exceeds, throwing, done);
        self.switch_to(throwing);
        self.throw_provided_error(at, "RangeError", "Invalid string length")?;
        self.switch_to(done);
        Ok(())
    }
}
