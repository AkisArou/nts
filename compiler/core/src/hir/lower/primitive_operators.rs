//! Operators whose operands can require `ToPrimitive`. Native operands keep
//! the original scalar lowering.

use super::assignments::Compound;
use super::primitive_conversion::{NumberHint, PrimitiveHint};
use super::{
    BinOp, BlockId, Diagnostic, FuncBuilder, HirType, ManagedType, NodeId, OpKind, Terminator,
    UnOp, ValueId, bitwise_operator_of, syntax,
};
use crate::hir::tags;

const STRING: HirType = HirType::Managed(ManagedType::String);

#[derive(Clone, Copy)]
pub(super) enum NumericUnary {
    Negate,
    Complement,
    Step(BinOp),
}

impl FuncBuilder<'_> {
    /// Arithmetic on an erased payload can produce a different primitive
    /// from the checker's result type. A typed consumer checks the payload,
    /// while an erased consumer keeps its actual tag.
    pub(super) fn claim_primitive_answer(&mut self, site: NodeId, value: ValueId) -> ValueId {
        if self.values[value.0 as usize].ty != HirType::Erased {
            return value;
        }
        self.primitive_answers.insert(value);
        let Some(want @ (HirType::NUMBER | HirType::BigInt | STRING)) = self.type_of(site) else {
            return value;
        };
        self.push(OpKind::claimed_unerase(value), want, self.origin(site))
    }

    /// An erased use of an arithmetic answer keeps its original value, even
    /// when a typed use has first claimed a narrower payload from it.
    pub(super) fn is_primitive_answer(&self, value: ValueId) -> bool {
        if let OpKind::Erase { value: narrow, .. } = self.values[value.0 as usize].kind
            && let OpKind::Unerase {
                value: original,
                licence: crate::hir::Licence::RepresentationClaim { .. },
                ..
            } = self.values[narrow.0 as usize].kind
        {
            return self.primitive_answers.contains(&original);
        }
        self.primitive_answers.contains(&value)
    }

    pub(super) fn may_be_object(&self, source: NodeId, value: ValueId) -> bool {
        let v = &self.values[value.0 as usize];
        if crate::hir::claims::is_claim(&v.kind) {
            return true;
        }
        match v.ty {
            HirType::Erased => !self.proven_primitive_operand(source, value),
            HirType::Managed(ref kind) => {
                !matches!(kind, ManagedType::String | ManagedType::Symbol)
            }
            _ => false,
        }
    }

    pub(super) fn primitive_binary(
        &mut self,
        site: NodeId,
        token: u16,
        sources: [NodeId; 2],
        values: [ValueId; 2],
    ) -> Option<Result<ValueId, Diagnostic>> {
        if !sources
            .into_iter()
            .zip(values)
            .any(|(source, value)| self.may_be_object(source, value))
        {
            return None;
        }
        if matches!(
            token,
            syntax::EQUALS_EQUALS_TOKEN | syntax::EXCLAMATION_EQUALS_TOKEN
        ) && sources.into_iter().zip(values).all(|(source, value)| {
            matches!(&self.values[value.0 as usize].ty, HirType::Managed(kind)
                    if !matches!(kind, ManagedType::String | ManagedType::Symbol))
                && self
                    .absences_of(self.through_assertions(source))
                    .is_some_and(|absent| absent.is_empty())
                && !crate::hir::claims::is_claim(&self.values[value.0 as usize].kind)
        }) {
            return None;
        }
        let result = match token {
            syntax::PLUS_TOKEN => self.primitive_add(site, sources, values),
            syntax::EQUALS_EQUALS_TOKEN | syntax::EXCLAMATION_EQUALS_TOKEN => self
                .primitive_equality(
                    site,
                    sources,
                    values,
                    token == syntax::EXCLAMATION_EQUALS_TOKEN,
                ),
            syntax::LESS_THAN_TOKEN => self.primitive_relation(site, sources, values, BinOp::Lt),
            syntax::LESS_THAN_EQUALS_TOKEN => {
                self.primitive_relation(site, sources, values, BinOp::Le)
            }
            syntax::GREATER_THAN_TOKEN => self.primitive_relation(site, sources, values, BinOp::Gt),
            syntax::GREATER_THAN_EQUALS_TOKEN => {
                self.primitive_relation(site, sources, values, BinOp::Ge)
            }
            _ => {
                let operation = match token {
                    syntax::MINUS_TOKEN => Compound::Op(BinOp::Sub),
                    syntax::ASTERISK_TOKEN => Compound::Op(BinOp::Mul),
                    syntax::SLASH_TOKEN => Compound::Op(BinOp::Div),
                    syntax::PERCENT_TOKEN => Compound::Op(BinOp::Rem),
                    syntax::ASTERISK_ASTERISK_TOKEN => Compound::Exponentiate,
                    _ => Compound::Op(super::operators::bitwise_operator(token)?),
                };
                self.primitive_arithmetic(site, sources, values, operation)
            }
        };
        Some(result.map(|value| self.claim_primitive_answer(site, value)))
    }

    pub(super) fn primitive_compound(
        &mut self,
        site: NodeId,
        sources: [NodeId; 2],
        values: [ValueId; 2],
        operation: Compound,
    ) -> Option<Result<ValueId, Diagnostic>> {
        if !sources
            .into_iter()
            .zip(values)
            .any(|(source, value)| self.may_be_object(source, value))
        {
            return None;
        }
        let result = match operation {
            Compound::Op(BinOp::Add) => self.primitive_add(site, sources, values),
            _ => self.primitive_arithmetic(site, sources, values, operation),
        };
        Some(result.map(|value| self.claim_primitive_answer(site, value)))
    }

    fn primitive_add(
        &mut self,
        site: NodeId,
        [left, right]: [NodeId; 2],
        [lhs, rhs]: [ValueId; 2],
    ) -> Result<ValueId, Diagnostic> {
        let lhs = self.convert_to_primitive(site, left, lhs, PrimitiveHint::Default)?;
        let rhs = self.convert_to_primitive(site, right, rhs, PrimitiveHint::Default)?;
        let lty = self.values[lhs.0 as usize].ty.clone();
        let rty = self.values[rhs.0 as usize].ty.clone();
        if lty == STRING || rty == STRING {
            return self.primitive_concat(site, (left, lhs), (right, rhs));
        }
        if lty != HirType::Erased && rty != HirType::Erased {
            let lhs = self.number_from_primitive(site, lhs, NumberHint::Numeric, false)?;
            let rhs = self.number_from_primitive(site, rhs, NumberHint::Numeric, false)?;
            return self.numeric_binary_values(site, Compound::Op(BinOp::Add), [lhs, rhs]);
        }
        let is_text = self.either_tag(site, [lhs, rhs], tags::STRING)?;
        let concat = self.new_block();
        let numeric = self.new_block();
        let done = self.new_block();
        let answer = self.push_block_param(done, HirType::Erased, self.origin(site));
        self.branch_empty(is_text, concat, numeric);
        self.switch_to(concat);
        let text = self.primitive_concat(site, (left, lhs), (right, rhs))?;
        self.primitive_jump(site, done, text)?;
        self.switch_to(numeric);
        let lhs = self.numeric_primitive(site, lhs)?;
        let rhs = self.numeric_primitive(site, rhs)?;
        let sum = self.numeric_binary_values(site, Compound::Op(BinOp::Add), [lhs, rhs])?;
        self.primitive_jump(site, done, sum)?;
        self.switch_to(done);
        Ok(answer)
    }

    fn primitive_concat(
        &mut self,
        site: NodeId,
        (left, lhs): (NodeId, ValueId),
        (right, rhs): (NodeId, ValueId),
    ) -> Result<ValueId, Diagnostic> {
        let lhs = self.primitive_implicit_string(left, lhs)?;
        let rhs = self.primitive_implicit_string(right, rhs)?;
        self.checked_concat(site, lhs, rhs)
    }

    fn primitive_arithmetic(
        &mut self,
        site: NodeId,
        [left, right]: [NodeId; 2],
        [lhs, rhs]: [ValueId; 2],
        operation: Compound,
    ) -> Result<ValueId, Diagnostic> {
        let lhs = self.numeric_operand(site, left, lhs)?;
        let rhs = self.numeric_operand(site, right, rhs)?;
        self.numeric_binary_values(site, operation, [lhs, rhs])
    }

    pub(super) fn numeric_operand(
        &mut self,
        site: NodeId,
        source: NodeId,
        value: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let primitive = self.convert_to_primitive(site, source, value, PrimitiveHint::Number)?;
        if primitive == value && self.only_primitives(source) {
            self.number_from_primitive(site, primitive, NumberHint::Numeric, true)
        } else {
            self.numeric_primitive(site, primitive)
        }
    }

    /// Erased numeric operands keep the `BigInt` case and normalize every
    /// Number case before the next operand is converted.
    fn numeric_primitive(&mut self, site: NodeId, value: ValueId) -> Result<ValueId, Diagnostic> {
        if self.values[value.0 as usize].ty != HirType::Erased {
            return self.number_from_primitive(site, value, NumberHint::Numeric, false);
        }
        self.throw_numeric_tag(site, value, tags::SYMBOL, "Symbol")?;
        let is_bigint = self.primitive_tag_test(site, value, tags::BIGINT);
        let bigint = self.new_block();
        let number = self.new_block();
        let done = self.new_block();
        let answer = self.push_block_param(done, HirType::Erased, self.origin(site));
        self.branch_empty(is_bigint, bigint, number);
        self.switch_to(bigint);
        self.primitive_jump(site, done, value)?;
        self.switch_to(number);
        let number = self.call_runtime(
            "nts_value_to_number",
            vec![value],
            HirType::NUMBER,
            &self.origin(site),
        );
        self.primitive_jump(site, done, number)?;
        self.switch_to(done);
        Ok(answer)
    }

    pub(super) fn apply_numeric_unary(
        &mut self,
        site: NodeId,
        value: ValueId,
        op: NumericUnary,
    ) -> Result<ValueId, Diagnostic> {
        if self.values[value.0 as usize].ty != HirType::Erased {
            return self.native_numeric_unary(site, value, op);
        }
        let bigint = self.new_block();
        let number = self.new_block();
        let done = self.new_block();
        let origin = self.origin(site);
        let answer = self.push_block_param(done, HirType::Erased, origin.clone());
        let kind = self.primitive_tag_test(site, value, tags::BIGINT);
        self.branch_empty(kind, bigint, number);
        for (block, kind) in [(bigint, HirType::BigInt), (number, HirType::NUMBER)] {
            self.switch_to(block);
            let input = self.push(OpKind::unerase(value), kind, origin.clone());
            let result = self.native_numeric_unary(site, input, op)?;
            self.primitive_jump(site, done, result)?;
        }
        self.switch_to(done);
        Ok(answer)
    }

    fn native_numeric_unary(
        &mut self,
        site: NodeId,
        value: ValueId,
        op: NumericUnary,
    ) -> Result<ValueId, Diagnostic> {
        let ty = self.values[value.0 as usize].ty.clone();
        let origin = self.origin(site);
        let (op, constant, literal) = match op {
            NumericUnary::Negate => {
                return Ok(self.push(
                    OpKind::Unary {
                        op: UnOp::Neg,
                        operand: value,
                    },
                    ty,
                    origin,
                ));
            }
            NumericUnary::Complement => (BinOp::BitXor, -1, -1.0),
            NumericUnary::Step(op) => (op, 1, 1.0),
        };
        let constant = if ty == HirType::BigInt {
            OpKind::ConstInt(constant)
        } else {
            OpKind::ConstFloat(literal)
        };
        let kind = if ty == HirType::BigInt {
            ty
        } else {
            HirType::NUMBER
        };
        let other = self.push(constant, kind, origin);
        self.native_numeric_binary(site, Compound::Op(op), [value, other])
    }

    fn numeric_binary_values(
        &mut self,
        site: NodeId,
        operation: Compound,
        [lhs, rhs]: [ValueId; 2],
    ) -> Result<ValueId, Diagnostic> {
        let types = [
            self.values[lhs.0 as usize].ty.clone(),
            self.values[rhs.0 as usize].ty.clone(),
        ];
        if !types.contains(&HirType::Erased) {
            return if (types[0] == HirType::BigInt) == (types[1] == HirType::BigInt) {
                self.native_numeric_binary(site, operation, [lhs, rhs])
            } else {
                self.numeric_kind_error(
                    site,
                    "Cannot mix BigInt and other types, use explicit conversions",
                )
            };
        }
        let left_kind = self.kind_test(site, lhs, tags::BIGINT)?;
        let right_kind = self.kind_test(site, rhs, tags::BIGINT)?;
        let origin = self.origin(site);
        let mixed = self.push(
            OpKind::Binary {
                op: BinOp::Ne,
                lhs: left_kind,
                rhs: right_kind,
            },
            HirType::Bool,
            origin.clone(),
        );
        let throws = self.new_block();
        let apply = self.new_block();
        self.branch_empty(mixed, throws, apply);
        self.switch_to(throws);
        self.throw_provided_error(
            site,
            "TypeError",
            "Cannot mix BigInt and other types, use explicit conversions",
        )?;
        self.terminate(Terminator::Unreachable);
        self.switch_to(apply);
        if let Some(known) = types.iter().find(|ty| **ty != HirType::Erased) {
            let kind = if *known == HirType::BigInt {
                HirType::BigInt
            } else {
                HirType::NUMBER
            };
            let lhs = self.read_numeric_kind(site, lhs, &kind)?;
            let rhs = self.read_numeric_kind(site, rhs, &kind)?;
            return self.native_numeric_binary(site, operation, [lhs, rhs]);
        }
        self.numeric_pair_result(site, operation, [lhs, rhs], left_kind)
    }

    fn numeric_pair_result(
        &mut self,
        site: NodeId,
        operation: Compound,
        [lhs, rhs]: [ValueId; 2],
        is_bigint: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let big = self.new_block();
        let number = self.new_block();
        let done = self.new_block();
        let answer = self.push_block_param(done, HirType::Erased, self.origin(site));
        self.branch_empty(is_bigint, big, number);
        for (block, kind) in [(big, HirType::BigInt), (number, HirType::NUMBER)] {
            self.switch_to(block);
            let left = self.read_numeric_kind(site, lhs, &kind)?;
            let right = self.read_numeric_kind(site, rhs, &kind)?;
            let result = self.native_numeric_binary(site, operation, [left, right])?;
            self.primitive_jump(site, done, result)?;
        }
        self.switch_to(done);
        Ok(answer)
    }

    fn native_numeric_binary(
        &mut self,
        site: NodeId,
        operation: Compound,
        [lhs, rhs]: [ValueId; 2],
    ) -> Result<ValueId, Diagnostic> {
        let ty = if self.values[lhs.0 as usize].ty == HirType::BigInt {
            HirType::BigInt
        } else {
            HirType::NUMBER
        };
        let lhs = self.coerce(lhs, &ty, site)?;
        let rhs = self.coerce(rhs, &ty, site)?;
        let origin = self.origin(site);
        match operation {
            Compound::Exponentiate => self.exponentiate(site, ty, lhs, rhs),
            Compound::Op(BinOp::UShr) if ty == HirType::BigInt => self
                .numeric_kind_error(site, "BigInts have no unsigned right shift, use >> instead"),
            Compound::Op(op) if bitwise_operator_of(op) => {
                self.push_bitwise(site, op, lhs, rhs, ty, &origin)
            }
            Compound::Op(op) => {
                self.require_bigint_divisor(site, op, lhs, rhs)?;
                Ok(self.push(OpKind::Binary { op, lhs, rhs }, ty, origin))
            }
        }
    }

    fn numeric_kind_error(&mut self, site: NodeId, message: &str) -> Result<ValueId, Diagnostic> {
        self.throw_provided_error(site, "TypeError", message)?;
        let unreachable = self.new_block();
        self.switch_to(unreachable);
        Ok(self.push(OpKind::ConstUndefined, HirType::Erased, self.origin(site)))
    }

    fn read_numeric_kind(
        &mut self,
        site: NodeId,
        value: ValueId,
        ty: &HirType,
    ) -> Result<ValueId, Diagnostic> {
        if self.values[value.0 as usize].ty == HirType::Erased {
            Ok(self.push(OpKind::unerase(value), ty.clone(), self.origin(site)))
        } else {
            self.coerce(value, ty, site)
        }
    }

    fn primitive_relation(
        &mut self,
        site: NodeId,
        [left, right]: [NodeId; 2],
        [lhs, rhs]: [ValueId; 2],
        op: BinOp,
    ) -> Result<ValueId, Diagnostic> {
        let lhs = self.convert_to_primitive(site, left, lhs, PrimitiveHint::Number)?;
        let rhs = self.convert_to_primitive(site, right, rhs, PrimitiveHint::Number)?;
        for value in [lhs, rhs] {
            match self.values[value.0 as usize].ty {
                HirType::Erased => self.throw_numeric_tag(site, value, tags::SYMBOL, "Symbol")?,
                HirType::Managed(ManagedType::Symbol) => {
                    let _ = self.numeric_type_error(site, "Symbol")?;
                }
                _ => {}
            }
        }
        let origin = self.origin(site);
        let lty = self.values[lhs.0 as usize].ty.clone();
        if lty == self.values[rhs.0 as usize].ty
            && (lty == STRING || lty == HirType::NUMBER || lty == HirType::BigInt)
        {
            return Ok(self.push(OpKind::Binary { op, lhs, rhs }, HirType::Bool, origin));
        }
        let lhs = self.coerce(lhs, &HirType::Erased, left)?;
        let rhs = self.coerce(rhs, &HirType::Erased, right)?;
        let check_right = self.new_block();
        let numbers = self.new_block();
        let other = self.new_block();
        let done = self.new_block();
        let answer = self.push_block_param(done, HirType::Bool, origin.clone());
        let lhs_is_number = self.primitive_tag_test(site, lhs, tags::NUMBER);
        self.branch_empty(lhs_is_number, check_right, other);
        self.switch_to(check_right);
        let rhs_is_number = self.primitive_tag_test(site, rhs, tags::NUMBER);
        self.branch_empty(rhs_is_number, numbers, other);
        self.switch_to(numbers);
        let lnumber = self.push(OpKind::unerase(lhs), HirType::NUMBER, origin.clone());
        let rnumber = self.push(OpKind::unerase(rhs), HirType::NUMBER, origin.clone());
        let compared = self.push(
            OpKind::Binary {
                op,
                lhs: lnumber,
                rhs: rnumber,
            },
            HirType::Bool,
            origin.clone(),
        );
        self.terminate(Terminator::Jump {
            target: done,
            args: vec![compared],
        });
        self.switch_to(other);
        let order = self.call_runtime(
            "nts_primitive_order",
            vec![lhs, rhs],
            HirType::NUMBER,
            &origin,
        );
        let zero = self.push(OpKind::ConstFloat(0.0), HirType::NUMBER, origin.clone());
        let compared = self.push(
            OpKind::Binary {
                op,
                lhs: order,
                rhs: zero,
            },
            HirType::Bool,
            origin,
        );
        self.terminate(Terminator::Jump {
            target: done,
            args: vec![compared],
        });
        self.switch_to(done);
        Ok(answer)
    }

    fn primitive_equality(
        &mut self,
        site: NodeId,
        sources: [NodeId; 2],
        operands: [ValueId; 2],
        invert: bool,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(site);
        let lhs = self.coerce(operands[0], &HirType::Erased, sources[0])?;
        let rhs = self.coerce(operands[1], &HirType::Erased, sources[1])?;
        let mut values = [lhs, rhs];
        for index in 0..2 {
            let other = 1 - index;
            if !self.may_be_object(sources[index], operands[index])
                || !self.can_trigger_object_equality_conversion(operands[other])
            {
                continue;
            }
            let convert = self.new_block();
            let skip = self.new_block();
            let done = self.new_block();
            let answer = self.push_block_param(done, HirType::Erased, origin.clone());
            self.branch_equality_conversion(site, values[index], values[other], convert, skip);
            self.switch_to(convert);
            let primitive = self.convert_to_primitive(
                site,
                sources[index],
                operands[index],
                PrimitiveHint::Default,
            )?;
            self.primitive_jump(site, done, primitive)?;
            self.switch_to(skip);
            self.primitive_jump(site, done, values[index])?;
            self.switch_to(done);
            values[index] = answer;
        }
        let equal = self.call_runtime(
            "nts_primitive_equal",
            Vec::from(values),
            HirType::Bool,
            &origin,
        );
        Ok(if invert {
            self.push(
                OpKind::Unary {
                    op: UnOp::Not,
                    operand: equal,
                },
                HirType::Bool,
                origin,
            )
        } else {
            equal
        })
    }

    fn can_trigger_object_equality_conversion(&self, value: ValueId) -> bool {
        let value = &self.values[value.0 as usize];
        crate::hir::claims::is_claim(&value.kind)
            || (!matches!(value.kind, OpKind::ConstNull | OpKind::ConstUndefined)
                && matches!(
                    value.ty,
                    HirType::Erased
                        | HirType::Bool
                        | HirType::BigInt
                        | HirType::Int { .. }
                        | HirType::Float { .. }
                        | HirType::Managed(ManagedType::String | ManagedType::Symbol)
                ))
    }

    fn branch_equality_conversion(
        &mut self,
        site: NodeId,
        object: ValueId,
        other: ValueId,
        convert: BlockId,
        skip: BlockId,
    ) {
        let origin = self.origin(site);
        let maybe = self.new_block();
        let object = self.primitive_tag(site, object);
        self.branch_on_an_object_tag(object, maybe, skip, &origin);
        self.switch_to(maybe);
        let other_tag = self.primitive_tag(site, other);
        let primitive = self.new_block();
        self.branch_on_an_object_tag(other_tag, skip, primitive, &origin);
        self.switch_to(primitive);
        for absent in [tags::UNDEFINED, tags::NULL] {
            let is_absent = self.compare_tag(other_tag, BinOp::Eq, absent, &origin);
            let next = self.new_block();
            self.branch_empty(is_absent, skip, next);
            self.switch_to(next);
        }
        self.terminate(Terminator::Jump {
            target: convert,
            args: Vec::new(),
        });
    }

    fn primitive_tag_test(&mut self, site: NodeId, value: ValueId, wanted: u32) -> ValueId {
        let tag = self.primitive_tag(site, value);
        self.compare_tag(tag, BinOp::Eq, wanted, &self.origin(site))
    }

    fn kind_test(&mut self, site: NodeId, value: ValueId, tag: u32) -> Result<ValueId, Diagnostic> {
        let value = self.coerce(value, &HirType::Erased, site)?;
        Ok(self.primitive_tag_test(site, value, tag))
    }

    fn either_tag(
        &mut self,
        site: NodeId,
        [lhs, rhs]: [ValueId; 2],
        tag: u32,
    ) -> Result<ValueId, Diagnostic> {
        let left = self.kind_test(site, lhs, tag)?;
        let right = self.kind_test(site, rhs, tag)?;
        let done = self.new_block();
        let origin = self.origin(site);
        let answer = self.push_block_param(done, HirType::Bool, origin.clone());
        let other = self.new_block();
        self.terminate(Terminator::Branch {
            cond: left,
            then_target: done,
            then_args: vec![left],
            else_target: other,
            else_args: Vec::new(),
        });
        self.switch_to(other);
        self.terminate(Terminator::Jump {
            target: done,
            args: vec![right],
        });
        self.switch_to(done);
        Ok(answer)
    }

    pub(super) fn branch_empty(
        &mut self,
        cond: ValueId,
        then_target: BlockId,
        else_target: BlockId,
    ) {
        self.terminate(Terminator::Branch {
            cond,
            then_target,
            then_args: Vec::new(),
            else_target,
            else_args: Vec::new(),
        });
    }

    pub(super) fn primitive_jump(
        &mut self,
        site: NodeId,
        target: BlockId,
        value: ValueId,
    ) -> Result<(), Diagnostic> {
        let value = self.coerce(value, &HirType::Erased, site)?;
        self.terminate(Terminator::Jump {
            target,
            args: vec![value],
        });
        Ok(())
    }
}
