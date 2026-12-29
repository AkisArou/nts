//! `JSON.stringify`'s third argument: the text with a gap at every level.
//!
//! The writers know nothing of a gap, so a call without one pays nothing for
//! it. A call with one writes the compact text and the runtime opens it up in
//! one pass (`nts_json_indent`): the grammar alone says where every line break
//! goes, and an object whose members were all omitted is already `{}`.

use super::STRING;
use nts_diagnostics::Diagnostic;
use nts_semantic_schema::{NodeId, syntax};

use crate::hir::lower::{FuncBuilder, HirType, OpKind, ValueId};
use crate::hir::runtime::STRING_JOIN_LIMIT_TYPE;

/// The longest gap there is (25.5.2.1, steps 7 and 8).
const LONGEST: f64 = 10.0;

impl FuncBuilder<'_> {
    /// The gap `space` asks for, evaluated here: `None` where it is absent.
    ///
    /// A number asks for that many spaces and a string for its own first ten
    /// units, which is one question: the units before a bound, of ten spaces
    /// or of the string. `substring` reads a bound as the specification reads
    /// `space`: truncated, `NaN` and anything negative as zero.
    pub(super) fn json_gap(&mut self, space: NodeId) -> Result<Option<ValueId>, Diagnostic> {
        if self.json_argument_is_absent(space) {
            return Ok(None);
        }
        let value = self.lower_expression(space)?;
        let origin = self.origin(space);
        let (text, end) = match self.values[value.0 as usize].ty.clone() {
            HirType::Int { .. } | HirType::Float { .. } => {
                let spaces = self.push(
                    OpKind::ConstString(" ".repeat(LONGEST as usize).into()),
                    STRING,
                    origin.clone(),
                );
                (spaces, self.coerce(value, &HirType::NUMBER, space)?)
            }
            ty if ty == STRING
                && self
                    .absences_of(space)
                    .is_some_and(|absent| absent.is_empty()) =>
            {
                let end = self.push(OpKind::ConstFloat(LONGEST), HirType::NUMBER, origin.clone());
                (value, end)
            }
            _ => {
                return Err(self.unsupported(
                    space,
                    "`JSON.stringify` with an indent that is neither a number nor a string",
                ));
            }
        };
        let start = self.push(OpKind::ConstFloat(0.0), HirType::NUMBER, origin.clone());
        Ok(Some(self.runtime_call(
            "nts_str_substring",
            vec![text, start, end],
            STRING,
            origin,
        )))
    }

    /// Whether an argument is written `null`, `undefined` or `void 0`, which
    /// both the replacer and the indent read as none.
    pub(super) fn json_argument_is_absent(&self, argument: NodeId) -> bool {
        let source = self.through_assertions(argument);
        matches!(
            self.kind_of(source),
            Some(syntax::NULL_KEYWORD | syntax::VOID_EXPRESSION)
        ) || self.is_the_undefined_literal(source)
    }

    /// `text` with `gap` at every level, which throws past the string limit.
    pub(super) fn json_indented(
        &mut self,
        id: NodeId,
        text: ValueId,
        gap: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(id);
        let limit = self.push(
            OpKind::ConstInt(i128::from(self.string_limit().units())),
            STRING_JOIN_LIMIT_TYPE,
            origin.clone(),
        );
        let result = self.runtime_call("nts_json_indent", vec![text, gap, limit], STRING, origin);
        self.guard_refusal(id, result)?;
        Ok(result)
    }
}
