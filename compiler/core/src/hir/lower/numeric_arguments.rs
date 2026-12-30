//! Primitive `ToNumber` at language-defined builtin argument positions.
//!
//! A helper's `f64` parameter also stores array elements and native arguments;
//! its representation grants no conversion. This catalog is the semantic
//! authority. Only `undefined` selects a default: `null`
//! always follows `ToNumber(null)` to positive zero.

use super::primitive_conversion::{NumberHint, PrimitiveHint};
use super::{
    BinOp, Binds, BlockId, Diagnostic, FuncBuilder, HirType, ManagedType, MethodsOf, NodeId,
    OpKind, Terminator, TypeId, ValueId, Walk, syntax,
};
use crate::hir::tags;
use nts_semantic_schema::TupleElementKind;

#[derive(Clone, Copy)]
pub(super) enum Builtin<'a> {
    Method(MethodsOf, &'a str),
    Math,
    GlobalPredicate,
    NumberPredicate,
    StringFactory,
    NumberMethod(&'a str),
    BigIntWidth,
    ParseRadix,
    TypedOf { bigint: bool },
}

#[derive(Clone, Copy)]
pub(super) enum Undefined {
    ToNumber,
    Constant(f64),
}

#[derive(Clone, Copy)]
enum NumberSource {
    Primitive,
    Expression(NodeId),
    Runtime,
}

#[derive(Clone, Copy)]
enum Width {
    Omitted,
    Supplied(NodeId, ValueId),
    Conditional { value: ValueId, present: ValueId },
}

/// Whether `position` of `builtin` is one the catalog converts to a number.
/// A string method's other positions are its string parameters.
pub(super) fn is_numeric_position(builtin: Builtin<'_>, position: usize) -> bool {
    contract(builtin, position).is_some()
}

/// Positions count source arguments from one, excluding the receiver.
fn contract(builtin: Builtin<'_>, position: usize) -> Option<Undefined> {
    use Builtin as B;
    use MethodsOf::{Array, String};
    use Undefined::{Constant, ToNumber};
    match (builtin, position) {
        (
            B::Method(_, "slice")
            | B::Method(String, "substring" | "substr" | "lastIndexOf" | "endsWith"),
            2,
        )
        | (B::Method(Array, "fill" | "copyWithin"), 3) => Some(Constant(f64::INFINITY)),
        (B::Method(String, "split"), 2) => Some(Constant(4_294_967_295.0)),
        (B::NumberMethod("toString"), 1) => Some(Constant(10.0)),
        (B::Math | B::StringFactory | B::TypedOf { bigint: false }, 1..)
        | (
            B::GlobalPredicate
            | B::BigIntWidth
            | B::NumberMethod("toFixed" | "toPrecision" | "toExponential")
            | B::Method(_, "at" | "slice")
            | B::Method(Array, "splice" | "toSpliced" | "with" | "copyWithin")
            | B::Method(
                String,
                "charAt" | "charCodeAt" | "codePointAt" | "substring" | "substr" | "repeat"
                | "padStart" | "padEnd",
            ),
            1,
        )
        | (
            B::ParseRadix
            | B::Method(
                Array,
                "splice" | "toSpliced" | "lastIndexOf" | "fill" | "copyWithin" | "indexOf"
                | "includes",
            )
            | B::Method(String, "indexOf" | "includes" | "startsWith"),
            2,
        ) => Some(ToNumber),
        // Number predicates, array values/needles, BigInt elements, and every
        // other unlisted position are storage rather than a conversion point.
        _ => None,
    }
}

impl FuncBuilder<'_> {
    pub(super) fn tagged_method_number(
        &mut self,
        at: NodeId,
        methods: MethodsOf,
        name: &str,
        position: usize,
        value: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let undefined =
            contract(Builtin::Method(methods, name), position).expect("numeric method position");
        self.realm_number_argument(at, value, undefined, NumberHint::Number)
    }

    pub(super) fn builtin_string_unit_at(
        &mut self,
        at: NodeId,
        string: ValueId,
        argument: NodeId,
    ) -> Result<ValueId, Diagnostic> {
        let value = self.builtin_raw_argument(
            argument,
            contract(Builtin::Method(MethodsOf::String, "charCodeAt"), 1).is_some(),
        )?;
        let index = self.builtin_number_argument(
            (at, argument),
            Builtin::Method(MethodsOf::String, "charCodeAt"),
            1,
            value,
        )?;
        Ok(self.push(
            OpKind::StringUnitAt {
                string,
                index,
                checked: true,
            },
            HirType::NUMBER,
            self.origin(at),
        ))
    }

    /// Evaluate before conversion, retaining ordinary admission at storage,
    /// needle and text positions. Only a caller that owns ignored surplus
    /// arguments may supply its admitted arity in `ignored_after`.
    pub(super) fn builtin_raw_arguments(
        &mut self,
        builtin: Builtin<'_>,
        arguments: &[NodeId],
        ignored_after: Option<usize>,
    ) -> Result<Vec<ValueId>, Diagnostic> {
        arguments
            .iter()
            .enumerate()
            .map(|(index, source)| {
                let position = index + 1;
                let raw_absence = contract(builtin, position).is_some()
                    || ignored_after.is_some_and(|arity| position > arity);
                self.builtin_raw_argument(*source, raw_absence)
            })
            .collect()
    }

    /// Evaluate the supplied widths and surplus arguments before any numeric conversion.
    pub(super) fn significant_width_argument(
        &mut self,
        call: NodeId,
        arguments: &[NodeId],
    ) -> Result<Option<(NodeId, ValueId)>, Diagnostic> {
        let mut width = Width::Omitted;
        for &source in arguments {
            if let Some((operand, shape)) = self.argument_tuple_spread(source) {
                let position = shape.elements.first().copied();
                let fixed_arity = shape
                    .element_flags
                    .iter()
                    .all(|kind| *kind == TupleElementKind::Required);
                let tuple = self.lower_expression(operand)?;
                let array_backed = matches!(
                    self.values[tuple.0 as usize].ty,
                    HirType::Managed(ManagedType::Array(_))
                );
                if !array_backed && !fixed_arity {
                    return Err(
                        self.unsupported(source, "a Number width spread without a fixed tuple")
                    );
                }
                if matches!(width, Width::Supplied(..)) {
                    continue;
                }
                // Array-backed tuples can grow or shrink through a writable alias.
                if array_backed {
                    width = self.capture_array_width(operand, tuple, position, width)?;
                } else if let Some(position) = position {
                    let value = self.read_spread_position(tuple, 0, position, operand)?;
                    // The position type carries the meaning of a null reference.
                    let value = if self.values[value.0 as usize].ty.is_managed() {
                        self.erase_uniform_argument(
                            value,
                            operand,
                            Some((operand, Some(position))),
                        )?
                    } else {
                        value
                    };
                    width = self.supply_width(call, operand, value, width)?;
                }
            } else {
                let value = self.builtin_raw_argument(source, true)?;
                width = self.supply_width(call, source, value, width)?;
            }
        }
        Ok(match width {
            Width::Omitted => None,
            Width::Supplied(source, value) => Some((source, value)),
            Width::Conditional { value, .. } => Some((call, value)),
        })
    }

    fn supply_width(
        &mut self,
        call: NodeId,
        source: NodeId,
        next: ValueId,
        width: Width,
    ) -> Result<Width, Diagnostic> {
        let (value, present) = match width {
            Width::Omitted => return Ok(Width::Supplied(source, next)),
            Width::Supplied(..) => return Ok(width),
            Width::Conditional { value, present } => (value, present),
        };
        let fallback = self.new_block();
        let done = self.new_block();
        let selected = self.push_block_param(done, HirType::Erased, self.origin(call));
        self.terminate(Terminator::Branch {
            cond: present,
            then_target: done,
            then_args: vec![value],
            else_target: fallback,
            else_args: Vec::new(),
        });
        self.switch_to(fallback);
        let next = self.erase_uniform_argument(next, source, None)?;
        self.terminate(Terminator::Jump {
            target: done,
            args: vec![next],
        });
        self.switch_to(done);
        Ok(Width::Supplied(call, selected))
    }

    fn capture_array_width(
        &mut self,
        operand: NodeId,
        array: ValueId,
        position: Option<TypeId>,
        width: Width,
    ) -> Result<Width, Diagnostic> {
        let Walk::Counted {
            element,
            binds: Binds::Element,
        } = self.walk_of(operand, array, None, 1)?
        else {
            return Err(self.unsupported(
                operand,
                "a Number width spread without default array iteration",
            ));
        };
        let origin = self.origin(operand);
        let read = self.new_block();
        let done = self.new_block();
        let value = self.push_block_param(done, HirType::Erased, origin.clone());
        let present = self.push_block_param(done, HirType::Bool, origin.clone());
        if let Width::Conditional { value, present } = width {
            let check_length = self.new_block();
            self.terminate(Terminator::Branch {
                cond: present,
                then_target: done,
                then_args: vec![value, present],
                else_target: check_length,
                else_args: Vec::new(),
            });
            self.switch_to(check_length);
        }
        let zero = self.push(OpKind::ConstFloat(0.0), HirType::NUMBER, origin.clone());
        let length = self.push(OpKind::Length(array), HirType::NUMBER, origin.clone());
        let nonempty = self.push(
            OpKind::Binary {
                op: BinOp::Gt,
                lhs: length,
                rhs: zero,
            },
            HirType::Bool,
            origin.clone(),
        );
        let missing = self.push(OpKind::ConstUndefined, HirType::Erased, origin.clone());
        self.terminate(Terminator::Branch {
            cond: nonempty,
            then_target: read,
            then_args: Vec::new(),
            else_target: done,
            else_args: vec![missing, nonempty],
        });
        // Capture the value in this argument's turn before later effects.
        self.switch_to(read);
        let first = self.push(
            OpKind::ArrayGet {
                array,
                index: zero,
                checked: true,
            },
            element,
            origin,
        );
        let first = self.erase_uniform_argument(first, operand, Some((operand, position)))?;
        self.terminate(Terminator::Jump {
            target: done,
            args: vec![first, nonempty],
        });
        self.switch_to(done);
        Ok(Width::Conditional { value, present })
    }

    pub(super) fn builtin_raw_argument(
        &mut self,
        source: NodeId,
        raw_absence: bool,
    ) -> Result<ValueId, Diagnostic> {
        if !raw_absence {
            return self.lower_expression(source);
        }
        let literal = self.through_parentheses(source);
        let absence = if self.kind_of(literal) == Some(syntax::NULL_KEYWORD) {
            Some(OpKind::ConstNull)
        } else if self.is_the_undefined_literal(literal) {
            Some(OpKind::ConstUndefined)
        } else {
            None
        };
        if let Some(absence) = absence {
            // The call's number parameter is not the literal's representation:
            // raw evaluation precedes the builtin's ToNumber/default policy.
            return self.absent_at(absence, Some(HirType::Erased), source);
        }
        self.lower_expression(source)
    }

    /// Evaluate the source list before a builtin can throw while converting it.
    pub(super) fn builtin_arguments(
        &mut self,
        at: NodeId,
        builtin: Builtin<'_>,
        arguments: &[NodeId],
    ) -> Result<Vec<ValueId>, Diagnostic> {
        let values = self.builtin_raw_arguments(builtin, arguments, None)?;
        arguments
            .iter()
            .zip(values)
            .enumerate()
            .map(|(index, (source, value))| {
                self.builtin_number_argument((at, *source), builtin, index + 1, value)
            })
            .collect()
    }

    /// Test the raw value before numeric coercion can erase the distinction
    /// between an omitted width and an explicit NaN.
    pub(super) fn builtin_argument_maybe_undefined(
        &mut self,
        at: NodeId,
        source: NodeId,
        value: ValueId,
    ) -> Result<Option<ValueId>, Diagnostic> {
        let ty = &self.values[value.0 as usize].ty;
        if *ty != HirType::Erased
            && (!ty.is_managed()
                || self
                    .absences_of(source)
                    .is_some_and(|absent| !absent.contains(&tags::UNDEFINED)))
        {
            return Ok(None);
        }
        let value = self.coerce(value, &HirType::Erased, source)?;
        let tag = self.push(OpKind::TagOf { value }, I32, self.origin(at));
        Ok(Some(is_tag(self, at, tag, tags::UNDEFINED)))
    }

    pub(super) fn builtin_number_argument(
        &mut self,
        site: (NodeId, NodeId),
        builtin: Builtin<'_>,
        position: usize,
        value: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let Some(undefined) = contract(builtin, position) else {
            return Ok(value);
        };
        self.convert_builtin_number(site, value, undefined)
    }

    pub(super) fn convert_builtin_number(
        &mut self,
        (at, source): (NodeId, NodeId),
        value: ValueId,
        undefined: Undefined,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(at);
        let value = self.claim_as_erased(source, value);
        // Literal absences have no native scalar payload to erase. This is a
        // semantic numeric argument position, so consume the actual constant
        // with its catalog policy before asking for a representation change.
        match self.values[value.0 as usize].kind {
            OpKind::ConstUndefined => return Ok(self.builtin_undefined_value(at, undefined)),
            OpKind::ConstNull => {
                return Ok(self.push(OpKind::ConstFloat(0.0), HirType::NUMBER, origin));
            }
            _ => {}
        }
        let native = match self.values[value.0 as usize].ty {
            // An i32 is already a JavaScript number. Keep its width, as a
            // StringUnitAt index does, instead of pinning its loop to f64.
            HirType::Int { .. } | HirType::Float { .. } => {
                self.record_cut_conversion(at, source, value);
                Some(value)
            }
            HirType::Bool => {
                self.record_cut_conversion(at, source, value);
                Some(self.push(OpKind::Convert(value), HirType::NUMBER, origin))
            }
            HirType::BigInt => {
                self.record_cut_conversion(at, source, value);
                Some(self.numeric_type_error(at, "BigInt")?)
            }
            // A nullable managed symbol has the same pointer representation.
            // Only the source can prove the pointer cannot be an absence;
            // otherwise erasure below preserves its null/undefined tag.
            HirType::Managed(ManagedType::Symbol)
                if self
                    .absences_of(source)
                    .is_some_and(|absent| absent.is_empty()) =>
            {
                self.record_cut_conversion(at, source, value);
                Some(self.numeric_type_error(at, "Symbol")?)
            }
            _ => None,
        };
        if let Some(value) = native {
            return Ok(value);
        }
        let may_be_object = self.may_be_object(source, value);
        if may_be_object && self.values[value.0 as usize].ty != HirType::Erased {
            return self.convert_object_argument((at, source), value, undefined);
        }
        let value = self.coerce(value, &HirType::Erased, source)?;
        let source = if may_be_object {
            NumberSource::Expression(source)
        } else {
            NumberSource::Primitive
        };
        self.tagged_number(at, value, undefined, (source, NumberHint::Number))
    }

    fn convert_object_argument(
        &mut self,
        (at, source): (NodeId, NodeId),
        value: ValueId,
        undefined: Undefined,
    ) -> Result<ValueId, Diagnostic> {
        if matches!(undefined, Undefined::ToNumber)
            || (self.values[value.0 as usize].ty != HirType::Erased
                && self
                    .absences_of(self.through_assertions(source))
                    .is_some_and(|absent| !absent.contains(&tags::UNDEFINED)))
        {
            return self.coerce_to_number(at, source, value);
        }

        // A builtin default applies to the argument before conversion. An
        // object's valueOf returning undefined instead produces NaN.
        let erased = self.coerce(value, &HirType::Erased, source)?;
        let tag = self.primitive_tag(at, erased);
        let is_undefined = is_tag(self, at, tag, tags::UNDEFINED);
        let absent = self.new_block();
        let present = self.new_block();
        let merge = NumericMerge::new(self, at);
        self.branch_empty(is_undefined, absent, present);
        self.switch_to(absent);
        let default = self.builtin_undefined_value(at, undefined);
        merge.jump(self, default);
        self.switch_to(present);
        let number = self.coerce_to_number(at, source, value)?;
        let number = self.coerce(number, &HirType::NUMBER, at)?;
        merge.jump(self, number);
        self.switch_to(merge.block);
        Ok(merge.value)
    }

    pub(super) fn realm_number_argument(
        &mut self,
        at: NodeId,
        value: ValueId,
        undefined: Undefined,
        hint: NumberHint,
    ) -> Result<ValueId, Diagnostic> {
        self.tagged_number(at, value, undefined, (NumberSource::Runtime, hint))
    }

    fn tagged_number(
        &mut self,
        at: NodeId,
        value: ValueId,
        undefined: Undefined,
        conversion: (NumberSource, NumberHint),
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(at);
        let tag = self.push(OpKind::TagOf { value }, I32, origin.clone());
        let merge = NumericMerge::new(self, at);
        let number = self.new_block();
        let cold = self.new_block();
        let is_number = is_tag(self, at, tag, tags::NUMBER);
        self.terminate(Terminator::Branch {
            cond: is_number,
            then_target: number,
            then_args: Vec::new(),
            else_target: cold,
            else_args: Vec::new(),
        });
        self.switch_to(number);
        let number = self.push(OpKind::unerase(value), HirType::NUMBER, origin);
        merge.jump(self, number);
        self.switch_to(cold);
        self.non_number_builtin(at, (value, tag), undefined, conversion, &merge)?;
        self.switch_to(merge.block);
        Ok(merge.value)
    }

    fn non_number_builtin(
        &mut self,
        at: NodeId,
        (value, tag): (ValueId, ValueId),
        undefined: Undefined,
        (source, hint): (NumberSource, NumberHint),
        merge: &NumericMerge,
    ) -> Result<(), Diagnostic> {
        let absent = self.new_block();
        let next = self.new_block();
        let is_undefined = is_tag(self, at, tag, tags::UNDEFINED);
        self.terminate(Terminator::Branch {
            cond: is_undefined,
            then_target: absent,
            then_args: Vec::new(),
            else_target: next,
            else_args: Vec::new(),
        });
        self.switch_to(absent);
        let default = self.builtin_undefined_value(at, undefined);
        merge.jump(self, default);
        self.switch_to(next);
        for (expected, name) in [(tags::SYMBOL, "Symbol"), (tags::BIGINT, "BigInt")] {
            if expected == tags::BIGINT && hint == NumberHint::Explicit {
                continue;
            }
            let throwing = self.new_block();
            let next = self.new_block();
            let matches = is_tag(self, at, tag, expected);
            self.terminate(Terminator::Branch {
                cond: matches,
                then_target: throwing,
                then_args: Vec::new(),
                else_target: next,
                else_args: Vec::new(),
            });
            self.switch_to(throwing);
            self.numeric_type_error(at, name)?;
            self.terminate(Terminator::Unreachable);
            self.switch_to(next);
        }
        self.primitive_builtin_number(at, value, tag, (source, hint), merge)
    }

    fn builtin_undefined_value(&mut self, at: NodeId, undefined: Undefined) -> ValueId {
        let origin = self.origin(at);
        match undefined {
            Undefined::ToNumber => self.push(OpKind::ConstFloat(f64::NAN), HirType::NUMBER, origin),
            Undefined::Constant(number) => {
                self.push(OpKind::ConstFloat(number), HirType::NUMBER, origin)
            }
        }
    }

    fn primitive_builtin_number(
        &mut self,
        at: NodeId,
        value: ValueId,
        tag: ValueId,
        (source, hint): (NumberSource, NumberHint),
        merge: &NumericMerge,
    ) -> Result<(), Diagnostic> {
        let primitive = self.new_block();
        let bigint = (hint == NumberHint::Explicit).then_some(tags::BIGINT);
        for allowed in [tags::BOOLEAN, tags::STRING, tags::NULL]
            .into_iter()
            .chain(bigint)
        {
            let next = self.new_block();
            let matches = is_tag(self, at, tag, allowed);
            self.terminate(Terminator::Branch {
                cond: matches,
                then_target: primitive,
                then_args: Vec::new(),
                else_target: next,
                else_args: Vec::new(),
            });
            self.switch_to(next);
        }
        let origin = self.origin(at);
        match source {
            NumberSource::Expression(source) => {
                let number = self.coerce_to_number(at, source, value)?;
                merge.jump(self, number);
            }
            NumberSource::Runtime => {
                let value = self.descriptor_to_primitive(at, at, value, PrimitiveHint::Number)?;
                let number = self.number_from_primitive(at, value, hint, false)?;
                merge.jump(self, number);
            }
            NumberSource::Primitive => self.terminate(Terminator::Unreachable),
        }
        self.switch_to(primitive);
        let helper = if hint == NumberHint::Explicit {
            "nts_value_to_number_explicit"
        } else {
            "nts_value_to_number"
        };
        let converted = self.runtime_call(helper, vec![value], HirType::NUMBER, origin);
        merge.jump(self, converted);
        Ok(())
    }

    pub(super) fn numeric_type_error(
        &mut self,
        at: NodeId,
        kind: &str,
    ) -> Result<ValueId, Diagnostic> {
        self.throw_provided_error(
            at,
            "TypeError",
            &format!("Cannot convert a {kind} value to a number"),
        )?;
        let unreachable = self.new_block();
        if !self.is_terminated() {
            self.terminate(Terminator::Jump {
                target: unreachable,
                args: Vec::new(),
            });
        }
        self.switch_to(unreachable);
        Ok(self.push(
            OpKind::ConstFloat(f64::NAN),
            HirType::NUMBER,
            self.origin(at),
        ))
    }
}

pub(super) const I32: HirType = HirType::Int {
    bits: 32,
    signed: true,
};

struct NumericMerge {
    block: BlockId,
    value: ValueId,
}

impl NumericMerge {
    fn new(builder: &mut FuncBuilder<'_>, at: NodeId) -> Self {
        let block = builder.new_block();
        let value = builder.push_block_param(block, HirType::NUMBER, builder.origin(at));
        Self { block, value }
    }

    fn jump(&self, builder: &mut FuncBuilder<'_>, value: ValueId) {
        builder.terminate(Terminator::Jump {
            target: self.block,
            args: vec![value],
        });
    }
}

pub(super) fn is_tag(
    builder: &mut FuncBuilder<'_>,
    at: NodeId,
    tag: ValueId,
    expected: u32,
) -> ValueId {
    let origin = builder.origin(at);
    let expected = builder.push(OpKind::ConstInt(i128::from(expected)), I32, origin.clone());
    builder.push(
        OpKind::Binary {
            op: BinOp::Eq,
            lhs: tag,
            rhs: expected,
        },
        HirType::Bool,
        origin,
    )
}
