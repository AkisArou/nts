//! `Object.keys`, `Object.values` and `Object.entries` of an array or a typed
//! array: one element per index it has, ascending. A hole is not one.
//!
//! An array here has no properties beside its elements and its length, which
//! is not enumerable, so its indices are all its own enumerable keys. Nothing
//! the program wrote runs in the walk: it reads elements, never a getter.

use super::{
    BinOp, Diagnostic, FuncBuilder, HirType, ManagedType, NodeId, OpKind, Origin, Step, ValueId,
    iteration_callbacks::Iteration,
};
use crate::hir::array_helpers::ArrayOp;

/// What each index gives.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Column {
    Keys,
    Values,
    Entries,
}

impl FuncBuilder<'_> {
    /// The elements of an array or typed array `Object`'s statics can ask:
    /// `None` where `value` is neither.
    pub(super) fn indexed_elements(&self, value: ValueId) -> Option<HirType> {
        match &self.values[value.0 as usize].ty {
            HirType::Managed(ManagedType::Array(element) | ManagedType::View(element)) => {
                Some((**element).clone())
            }
            _ => None,
        }
    }

    /// `column` of `sequence`, an array of `ty`.
    pub(super) fn array_own_column(
        &mut self,
        id: NodeId,
        (sequence, element): (ValueId, &HirType),
        column: Column,
        ty: &HirType,
    ) -> Result<ValueId, Diagnostic> {
        let HirType::Managed(ManagedType::Array(answers)) = ty else {
            return Err(self.unsupported(id, "an `Object` static answering something not an array"));
        };
        let answers = (**answers).clone();
        let push = self.array_helper(id, ArrayOp::Push, &answers, "an `Object` static over")?;
        let origin = self.origin(id);
        let length = self.push(OpKind::Length(sequence), HirType::NUMBER, origin.clone());
        let out = self.array_with_room(length, ty, &origin);
        let can_have_holes = matches!(
            self.values[sequence.0 as usize].ty,
            HirType::Managed(ManagedType::Array(_))
        );
        let index = self.synthetic_symbol();
        let zero = self.push(OpKind::ConstFloat(0.0), HirType::NUMBER, origin.clone());
        self.bindings.insert(index, zero);
        let record = self.begin_loop(id, &[index], true, &origin)?;
        let at = self.bindings[&index];
        let more = self.push(
            OpKind::Binary {
                op: BinOp::Lt,
                lhs: at,
                rhs: length,
            },
            HirType::Bool,
            origin.clone(),
        );
        self.test_loop(more, &record);
        self.switch_to(record.body);
        if can_have_holes && crate::hir::widened_arrays::may_hold_values(element) {
            self.pass_over_a_value_hole(Iteration::Filter, (sequence, at), None, &record);
        }
        let reads = column != Column::Keys
            || (crate::hir::tags::payload_is_a_reference(element) && element.counting().is_none());
        let read = reads.then(|| {
            let read = self.push(
                OpKind::ArrayGet {
                    array: sequence,
                    index: at,
                    checked: true,
                },
                element.clone(),
                origin.clone(),
            );
            self.pass_over_a_reference_hole(&record, read, element, &origin);
            read
        });
        let given = match (column, read) {
            (Column::Values, Some(read)) => self.coerce(read, &answers, id)?,
            (Column::Entries, Some(read)) => {
                let key = self.index_as_a_key(at, &origin);
                self.pair_of(id, &answers, [key, read], None)?
            }
            _ => self.index_as_a_key(at, &origin),
        };
        self.runtime_call(push, vec![out, given], HirType::NUMBER, origin);
        self.end_loop(
            &record,
            Step::Count {
                name: index,
                by: 1.0,
            },
        )?;
        Ok(out)
    }

    fn index_as_a_key(&mut self, at: ValueId, origin: &Origin) -> ValueId {
        self.runtime_call(
            "nts_number_to_string",
            vec![at],
            HirType::Managed(ManagedType::String),
            origin.clone(),
        )
    }
}
