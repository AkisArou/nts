//! Extracted calls whose receiver arrives through the uniform callable entry.

use super::super::{Branch, MethodsOf, Op};
use super::{
    BinOp, Diagnostic, FuncBuilder, HirType, I32, ManagedType, NodeId, OpKind, STRING, Terminator,
    ValueId, Wrapper, entry, is_tag, name, tags,
};
use crate::hir::features::{IntrinsicId, RealmEntry, StringIndex};

impl FuncBuilder<'_> {
    /// Keep a known unsupported invocation at the compiler boundary. A
    /// statically absent receiver still reaches the builtin's `TypeError`.
    /// Uniform entries retain their checks for values that arrive erased.
    pub(in crate::hir::lower) fn check_extracted_call(
        &self,
        at: NodeId,
        this: Option<ValueId>,
        arguments: &[ValueId],
    ) -> Result<(), Diagnostic> {
        let Some(&function) = arguments.first() else {
            return Ok(());
        };
        let Some(intrinsic) = self.intrinsic_of_value(function) else {
            return Ok(());
        };
        let Some(receiver) = this.map(|value| self.extracted_operand(value)) else {
            return Ok(());
        };
        if matches!(receiver.kind, OpKind::ConstNull | OpKind::ConstUndefined) {
            return Ok(());
        }
        match entry(intrinsic) {
            RealmEntry::Unsupported => Err(self.extracted_call_refusal(
                at,
                intrinsic,
                "has no extracted call implementation",
            )),
            RealmEntry::ArrayAt
                if !matches!(
                    receiver.ty,
                    HirType::Erased | HirType::Managed(ManagedType::Array(_))
                ) =>
            {
                Err(self.extracted_call_refusal(at, intrinsic, "requires an array receiver"))
            }
            _ => Ok(()),
        }
    }

    fn extracted_operand(&self, mut value: ValueId) -> &Op {
        loop {
            let op = &self.values[value.0 as usize];
            let OpKind::Erase { value: source, .. } = op.kind else {
                return op;
            };
            value = source;
        }
    }

    fn extracted_call_refusal(
        &self,
        at: NodeId,
        intrinsic: IntrinsicId,
        reason: &str,
    ) -> Diagnostic {
        self.unsupported(
            at,
            &format!(
                "an extracted call of builtin `{}`, which {reason}",
                intrinsic.0
            ),
        )
    }

    pub(super) fn call_indexed_intrinsic(
        &mut self,
        at: NodeId,
        intrinsic: IntrinsicId,
        entry: RealmEntry,
        receiver: ValueId,
        first: ValueId,
    ) -> Result<Option<ValueId>, Diagnostic> {
        if entry == RealmEntry::StringIdentity {
            return self
                .require_wrapped_receiver(at, intrinsic, receiver, Wrapper::String)
                .map(Some);
        }
        let origin = self.origin(at);
        let tag = self.push(OpKind::TagOf { value: receiver }, I32, origin.clone());
        for absent in [tags::UNDEFINED, tags::NULL] {
            let is_absent = is_tag(self, at, tag, absent);
            let present = self.push(
                OpKind::Unary {
                    op: super::UnOp::Not,
                    operand: is_absent,
                },
                HirType::Bool,
                origin.clone(),
            );
            self.guard_realm_receiver(at, intrinsic, present)?;
        }
        match entry {
            RealmEntry::ArrayAt => self
                .extracted_array_at(at, intrinsic, receiver, first)
                .map(Some),
            RealmEntry::StringIndex(index) => self
                .extracted_string_index(at, intrinsic, receiver, first, index)
                .map(Some),
            RealmEntry::StringSearch { helper } => self
                .extracted_string_search(at, intrinsic, receiver, first, helper)
                .map(Some),
            RealmEntry::StringRepeat => self.extracted_string_repeat(at, receiver, first).map(Some),
            RealmEntry::StringHelper {
                helper, numbers, ..
            } => self
                .extracted_string_helper(at, intrinsic, receiver, first, helper, numbers)
                .map(Some),
            RealmEntry::Unsupported => {
                self.refuse_indexed_intrinsic(
                    at,
                    intrinsic,
                    "has no extracted call implementation",
                );
                Ok(None)
            }
            RealmEntry::Number | RealmEntry::OwnKey | RealmEntry::StringIdentity => {
                unreachable!("other intrinsic entry")
            }
        }
    }

    fn guard_realm_receiver(
        &mut self,
        at: NodeId,
        intrinsic: IntrinsicId,
        valid: ValueId,
    ) -> Result<(), Diagnostic> {
        let (good, wrong) = self.realm_guard(valid);
        self.switch_to(wrong);
        self.throw_provided_error(
            at,
            "TypeError",
            &format!("{} called on an incompatible receiver", intrinsic.0),
        )?;
        self.terminate(Terminator::Unreachable);
        self.switch_to(good);
        Ok(())
    }

    fn realm_guard(&mut self, valid: ValueId) -> (crate::hir::BlockId, crate::hir::BlockId) {
        let good = self.new_block();
        let wrong = self.new_block();
        self.terminate(Terminator::Branch {
            cond: valid,
            then_target: good,
            then_args: Vec::new(),
            else_target: wrong,
            else_args: Vec::new(),
        });
        (good, wrong)
    }

    fn refuse_indexed_intrinsic(&mut self, at: NodeId, intrinsic: IntrinsicId, reason: &str) {
        let origin = self.origin(at);
        let reason = self.push(
            OpKind::ConstString(format!("{} {reason}", intrinsic.0).into()),
            STRING,
            origin.clone(),
        );
        self.runtime_call("nts_refused", vec![reason], HirType::Void, origin);
        self.terminate(Terminator::Unreachable);
    }

    /// Array.prototype.at is generic, but an array's descriptor is the only
    /// indexed receiver this entry can read. The descriptor also supplies
    /// the element representation, which is not part of the call signature.
    fn extracted_array_at(
        &mut self,
        at: NodeId,
        intrinsic: IntrinsicId,
        receiver: ValueId,
        index: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(at);
        let array = self.runtime_call(
            "nts_is_array",
            vec![receiver],
            HirType::Bool,
            origin.clone(),
        );
        let (good, wrong) = self.realm_guard(array);
        self.switch_to(wrong);
        self.refuse_indexed_intrinsic(at, intrinsic, "requires an array receiver");
        self.switch_to(good);

        let count = HirType::Int {
            bits: 32,
            signed: false,
        };
        let length = self.runtime_call("nts_array_length", vec![receiver], count, origin.clone());
        let length = self.push(OpKind::Convert(length), HirType::NUMBER, origin.clone());
        let index = self.tagged_method_number(at, MethodsOf::Array, name(intrinsic), 1, index)?;
        let index = self.lower_to_integer_or_infinity(index, &origin);
        let zero = self.push(OpKind::ConstFloat(0.0), HirType::NUMBER, origin.clone());
        let negative = self.push(
            OpKind::Binary {
                op: BinOp::Lt,
                lhs: index,
                rhs: zero,
            },
            HirType::Bool,
            origin.clone(),
        );
        let relative = self.push(
            OpKind::Binary {
                op: BinOp::Add,
                lhs: length,
                rhs: index,
            },
            HirType::NUMBER,
            origin.clone(),
        );
        let index = self.lower_branching_value_at(
            at,
            HirType::NUMBER,
            negative,
            Branch::Value(relative),
            Branch::Value(index),
        )?;
        let null_slot = self.null_slot(None, &origin);
        Ok(self.runtime_call(
            "nts_array_element",
            vec![receiver, index, null_slot],
            HirType::Erased,
            origin,
        ))
    }

    fn extracted_string_helper(
        &mut self,
        at: NodeId,
        intrinsic: IntrinsicId,
        receiver: ValueId,
        first: ValueId,
        helper: &str,
        numbers: u8,
    ) -> Result<ValueId, Diagnostic> {
        let string = self.as_implicit_string_at(at, at, receiver)?;
        let mut args = vec![string];
        for position in 0..numbers {
            let value = ValueId(first.0 + u32::from(position));
            args.push(self.tagged_method_number(
                at,
                MethodsOf::String,
                name(intrinsic),
                usize::from(position) + 1,
                value,
            )?);
        }
        Ok(self.runtime_call(helper, args, self.returns.clone(), self.origin(at)))
    }

    fn extracted_string_index(
        &mut self,
        at: NodeId,
        intrinsic: IntrinsicId,
        receiver: ValueId,
        position: ValueId,
        kind: StringIndex,
    ) -> Result<ValueId, Diagnostic> {
        let string = self.as_implicit_string_at(at, at, receiver)?;
        let index =
            self.tagged_method_number(at, MethodsOf::String, name(intrinsic), 1, position)?;
        let origin = self.origin(at);
        Ok(match kind {
            StringIndex::Relative => {
                self.runtime_call("nts_str_relative_at", vec![string, index], STRING, origin)
            }
            StringIndex::CodeUnit => self.push(
                OpKind::StringUnitAt {
                    string,
                    index,
                    checked: true,
                },
                HirType::NUMBER,
                origin,
            ),
            StringIndex::CodePoint => {
                let value = self.runtime_call(
                    "nts_str_code_point_at",
                    vec![string, index],
                    HirType::NUMBER,
                    origin.clone(),
                );
                self.code_point_or_undefined(value, &origin)
            }
        })
    }

    fn extracted_string_search(
        &mut self,
        at: NodeId,
        intrinsic: IntrinsicId,
        receiver: ValueId,
        needle: ValueId,
        helper: &str,
    ) -> Result<ValueId, Diagnostic> {
        let string = self.as_implicit_string_at(at, at, receiver)?;
        let text = self.as_implicit_string_at(at, at, needle)?;
        let position = self.tagged_method_number(
            at,
            MethodsOf::String,
            name(intrinsic),
            2,
            ValueId(needle.0 + 1),
        )?;
        Ok(self.runtime_call(
            helper,
            vec![string, text, position],
            HirType::NUMBER,
            self.origin(at),
        ))
    }

    fn extracted_string_repeat(
        &mut self,
        at: NodeId,
        receiver: ValueId,
        count: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let string = self.as_implicit_string_at(at, at, receiver)?;
        let count = self.tagged_method_number(at, MethodsOf::String, "repeat", 1, count)?;
        self.guard_repeat_count(at, count)?;
        self.guard_repeat_length(at, string, count)?;
        Ok(self.runtime_call(
            "nts_str_repeat",
            vec![string, count],
            STRING,
            self.origin(at),
        ))
    }
}
