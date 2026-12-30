//! Indexed reads whose context can carry an absent element.

use super::{
    BinOp, Diagnostic, FuncBuilder, HirType, ManagedType, NodeId, OpKind, Terminator, UnOp,
    ValueId, access, erasable, syntax,
};

impl FuncBuilder<'_> {
    /// An erased store or return can observe `undefined`. Keep that meaning
    /// at the destination, even when the checker has narrowed the read itself.
    pub(super) fn lower_preserving_absence(
        &mut self,
        at: NodeId,
        destination: &HirType,
    ) -> Result<ValueId, Diagnostic> {
        if destination == &HirType::Erased
            && let Some(read) = self.lower_indexed_value_with_absence(self.through_parentheses(at))
        {
            return read;
        }
        self.lower_expecting(at, destination)
    }

    /// An erased consumer can observe `undefined` even when the checker types
    /// the element access as its payload. The current length, after the receiver
    /// and index have run, determines whether that payload exists.
    fn lower_indexed_value_with_absence(
        &mut self,
        at: NodeId,
    ) -> Option<Result<ValueId, Diagnostic>> {
        if self.kind_of(at) != Some(syntax::ELEMENT_ACCESS_EXPRESSION) {
            return None;
        }
        let children = self.children(at);
        let [receiver, index] = children.as_slice() else {
            return None;
        };
        let HirType::Managed(ManagedType::Array(element) | ManagedType::View(element)) =
            self.type_of(*receiver)?
        else {
            return None;
        };
        if *element == HirType::Erased
            || !erasable(&element)
            || self.pending_chain(*receiver)
            || self.names_a_property(at)
            || !matches!(
                self.type_of(*index),
                Some(HirType::Int { .. } | HirType::Float { .. })
            )
        {
            return None;
        }
        Some(self.read_index_or_undefined(at))
    }

    fn read_index_or_undefined(&mut self, at: NodeId) -> Result<ValueId, Diagnostic> {
        self.check_ambient_value_root(at)?;
        self.check_native_brand_read(at)?;
        let (array, index, guard) = self.element_access_parts(at)?;
        if let Some(guard) = guard {
            let key = access::index_key(self, at, index);
            access::require(self, at, &guard, &key, false)?;
        }
        self.read_from.insert(at, array);
        if !matches!(
            self.values[array.0 as usize].ty,
            HirType::Managed(ManagedType::Array(_) | ManagedType::View(_))
        ) {
            return self.element_of(at, array, index);
        }
        let origin = self.origin(at);
        let index = self.coerce(index, &HirType::NUMBER, at)?;
        let whole = self.push(
            OpKind::Unary {
                op: UnOp::ToUint32,
                operand: index,
            },
            HirType::Int {
                bits: 32,
                signed: false,
            },
            origin.clone(),
        );
        let offset = self.push(OpKind::Convert(whole), HirType::NUMBER, origin.clone());
        let canonical = self.push(
            OpKind::Binary {
                op: BinOp::Eq,
                lhs: index,
                rhs: offset,
            },
            HirType::Bool,
            origin.clone(),
        );
        let check_length = self.new_block();
        let absent = self.new_block();
        let present = self.new_block();
        let done = self.new_block();
        let answer = self.push_block_param(done, HirType::Erased, origin.clone());
        self.branch_empty(canonical, check_length, absent);
        self.switch_to(check_length);
        let length = self.push(OpKind::Length(array), HirType::NUMBER, origin.clone());
        let fits = self.push(
            OpKind::Binary {
                op: BinOp::Lt,
                lhs: offset,
                rhs: length,
            },
            HirType::Bool,
            origin.clone(),
        );
        self.branch_empty(fits, present, absent);

        self.switch_to(present);
        let read = self.element_of(at, array, offset)?;
        let read = self.coerce_from(read, &HirType::Erased, at, at)?;
        self.terminate(Terminator::Jump {
            target: done,
            args: vec![read],
        });
        self.switch_to(absent);
        let missing = self.push(OpKind::ConstUndefined, HirType::Erased, origin);
        self.terminate(Terminator::Jump {
            target: done,
            args: vec![missing],
        });
        self.switch_to(done);
        Ok(answer)
    }
}
