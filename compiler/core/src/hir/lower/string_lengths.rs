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

    pub(super) fn checked_concat(
        &mut self,
        at: NodeId,
        lhs: ValueId,
        rhs: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(at);
        let left_length = self.concat_length(lhs, &origin);
        let right_length = self.concat_length(rhs, &origin);
        let length = self.push(
            OpKind::Binary {
                op: BinOp::Add,
                lhs: left_length,
                rhs: right_length,
            },
            LENGTH,
            origin.clone(),
        );
        if self.string_length_bound(lhs) + self.string_length_bound(rhs)
            > f64::from(MAX_STRING_LENGTH)
        {
            let limit = self.push(
                OpKind::ConstInt(i128::from(MAX_STRING_LENGTH)),
                LENGTH,
                origin.clone(),
            );
            let exceeds = self.length_test(BinOp::Gt, length, limit, &origin);
            self.guard_string_length(at, exceeds)?;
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

    fn concat_length(&mut self, value: ValueId, origin: &Origin) -> ValueId {
        if let Some(&length) = self.concat_lengths.get(&value) {
            return length;
        }
        let length = match crate::hir::memory::storage::string_span_of(&self.values, value) {
            // String spans have integral bounds no greater than u32::MAX.
            #[allow(clippy::cast_possible_truncation)]
            Some(span) if span.is_singleton() => OpKind::ConstInt(span.hi as i128),
            _ => OpKind::Length(value),
        };
        self.push(length, LENGTH, origin.clone())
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
        let units = self.concat_length(pad, &origin);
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
