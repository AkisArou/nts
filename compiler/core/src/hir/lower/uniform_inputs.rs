//! Implementation-side primitive admission and defaults for uniform calls.
//!
//! The ordinary typed body keeps its ABI. Defaults already owned by a
//! parameter entry stay there; caller-filled defaults gain an implementation
//! prefix in the uniform entry, in the closure's original environment.

use nts_diagnostics::Diagnostic;
use nts_semantic_schema::{NodeId, syntax};
use std::collections::BTreeMap;

use super::{
    Absent, BinOp, Callee, ClassTest, ClosureInfo, ClosureSource, Func, FuncBuilder, HirType,
    ManagedType, Op, OpKind, Origin, Param, ParamShape, Terminator, TypeId, UnOp, ValueId,
};
use crate::hir::{native, tags};

/// A uniform dispatch descriptor preserves the exact count of its positional
/// operands. A trailing spread travels as a borrowed array.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct SuppliedShape {
    pub(super) positions: usize,
    pub(super) packed: bool,
    pub(super) spread: Option<(HirType, SpreadAbsence)>,
    pub(super) tuple_absences: Option<Vec<Absent>>,
}

impl SuppliedShape {
    fn positional_parameters(&self) -> usize {
        if self.packed { 1 } else { self.positions }
    }
}

pub(super) fn packed_arguments_type() -> HirType {
    HirType::Managed(ManagedType::Array(Box::new(HirType::Erased)))
}

/// What a null pointer can mean in the spread's backing array. Values in a
/// mutable tuple can move between positions before the call reads them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum SpreadAbsence {
    /// Every pointer absence in the array means one thing. `Undefined` says
    /// the element type admits `undefined`, so a hole reads as it.
    Uniform(Absent),
    /// The element type admits neither `null` nor `undefined`. No stored
    /// element is a null pointer, and a hole is no value of the type: its
    /// read stops by name (`hir::holes`).
    Excluded,
    Ambiguous,
}

impl SpreadAbsence {
    /// The one meaning a null pointer has in the concatenation of two
    /// spreads, if it has one. An excluded spread stores no null pointer, so
    /// it takes the other's meaning for `undefined`.
    pub(super) fn join(self, other: Self) -> Option<Self> {
        match (self, other) {
            _ if self == other => Some(self),
            (Self::Excluded, Self::Uniform(Absent::Undefined))
            | (Self::Uniform(Absent::Undefined), Self::Excluded) => {
                Some(Self::Uniform(Absent::Undefined))
            }
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct PositionalCall {
    pub(super) slot: u32,
    pub(super) fallback: usize,
    pub(super) by_arity: BTreeMap<usize, Vec<TypeId>>,
}

impl PositionalCall {
    pub(super) fn widest(&self) -> usize {
        self.by_arity
            .last_key_value()
            .map_or(self.fallback, |(&arity, _)| arity.max(self.fallback))
    }
}

struct Spread {
    array: ValueId,
    element: HirType,
    absence: SpreadAbsence,
    start: ValueId,
    end: ValueId,
    length: ValueId,
}

impl FuncBuilder<'_> {
    fn begin_supplied_entry(&mut self, entry: &Func, shape: &SuppliedShape) -> Option<Vec<Param>> {
        let (mut params, mut values) = super::signature_entries::uniform_params(
            entry.params.first()?,
            &[],
            &entry.origin,
            shape.positional_parameters() + usize::from(shape.spread.is_some()),
        )?;
        let first = super::super::UNIFORM_ARGUMENTS;
        if shape.packed {
            params[first].ty = packed_arguments_type();
            values[first].ty = packed_arguments_type();
        }
        if let Some((ty, _)) = &shape.spread {
            let at = first + shape.positional_parameters();
            params[at].ty = ty.clone();
            values[at].ty = ty.clone();
        }
        self.values = values;
        self.returns = HirType::Erased;
        self.raises = entry.raises;
        Some(params)
    }

    /// A bind forwards the caller's sequence after its retained prefix. It
    /// leaves a borrowed spread for the eventual target to interpret.
    pub(super) fn supplied_bound_entry(
        &mut self,
        name: String,
        entry: &Func,
        shape: &SuppliedShape,
        fields: &[super::Field],
        absences: &[Absent],
        (slot, packed): (u32, bool),
    ) -> Option<Func> {
        let origin = &entry.origin;
        let params = self.begin_supplied_entry(entry, shape)?;
        let mut read = |field: usize| {
            self.push(
                OpKind::FieldGet {
                    object: ValueId(0),
                    field: u32::try_from(field).expect("bound field index fits"),
                },
                fields[field].ty.clone(),
                origin.clone(),
            )
        };
        let mut args = vec![read(0), read(1)];
        let prefix: Vec<_> = (2..fields.len()).map(read).collect();
        let mut positions: Vec<_> = prefix
            .into_iter()
            .zip(fields[2..].iter().zip(absences))
            .map(|(value, (field, &absent))| self.erase_supplied(value, &field.ty, absent, origin))
            .collect();
        let first = super::super::UNIFORM_ARGUMENTS;
        let mut inputs = (first..params.len())
            .map(|at| ValueId(u32::try_from(at).expect("parameter index fits")));
        if packed {
            let array = if shape.packed && positions.is_empty() {
                ValueId(u32::try_from(first).ok()?)
            } else if shape.packed {
                let spread = self.packed_spread(positions.len(), origin);
                self.gather_supplied_rest(
                    0,
                    &positions,
                    &[spread],
                    &packed_arguments_type(),
                    origin,
                )?
            } else {
                positions.extend(inputs.clone().take(shape.positions));
                let length = self.argument_index(positions.len(), origin);
                self.gather_rest_positions(packed_arguments_type(), length, positions, origin)
            };
            args.push(array);
        } else {
            args.extend(positions);
            args.extend(inputs.clone().take(shape.positions));
        }
        if shape.spread.is_some() {
            args.extend(inputs.next_back());
        }
        let answer = self.push(
            OpKind::Call {
                callee: Callee::Closure { slot },
                args,
                frame: None,
            },
            HirType::Erased,
            origin.clone(),
        );
        self.terminate(Terminator::Return(Some(answer)));
        Some(self.finish(name, params, HirType::Erased, origin.clone(), false))
    }

    /// Adapt the supplied argument sequence to the implementation's uniform
    /// entry. The existing entry still owns scalar admission, default
    /// evaluation and result erasure. Only its rest position needs an array.
    pub(super) fn supplied_entry(
        &mut self,
        name: String,
        entry: &Func,
        (arity, rest, empty_number): (usize, Option<&HirType>, bool),
        shape: &SuppliedShape,
        positional: Option<&PositionalCall>,
    ) -> Option<Func> {
        let origin = &entry.origin;
        let mut params = self.begin_supplied_entry(entry, shape)?;
        let first = super::super::UNIFORM_ARGUMENTS;
        if positional.is_some() {
            // This adapter is a free function. A closure receiver in its
            // first parameter would make the stack planner count the
            // adapter itself as one of the closure's possible method bodies.
            let this = super::super::UNIFORM_THIS;
            params.swap(0, this);
            self.values[0].kind = OpKind::Param(u32::try_from(this).ok()?);
            self.values[this].kind = OpKind::Param(0);
        }
        if entry.abstract_declaration && positional.is_none() {
            self.terminate(Terminator::Unreachable);
            let mut declaration = self.finish(name, params, HirType::Erased, origin.clone(), false);
            declaration.abstract_declaration = true;
            return Some(declaration);
        }
        let value = |at| ValueId(u32::try_from(at).unwrap_or(u32::MAX));
        let positions: Vec<_> = if shape.packed {
            Vec::new()
        } else {
            (first..first + shape.positions).map(value).collect()
        };
        let spread_limit =
            positional.and_then(|call| self.consumed_spread_length(call, shape.positions, origin));
        let spreads = self.supplied_spreads(shape, spread_limit, origin)?;
        let undefined = self.push(OpKind::ConstUndefined, HirType::Erased, origin.clone());
        let mut args = vec![ValueId(0), value(super::super::UNIFORM_THIS)];
        for at in 0..arity {
            // Number() is +0, while Number(undefined) is NaN. Only a
            // supplied-sequence adapter can distinguish the two.
            let missing = if empty_number && at == 0 && positions.is_empty() {
                let zero = self.push(OpKind::ConstFloat(0.0), HirType::NUMBER, origin.clone());
                self.erase_supplied(zero, &HirType::NUMBER, Absent::Impossible, origin)
            } else {
                undefined
            };
            let raw = if let Some(&raw) = positions.get(at) {
                raw
            } else if shape.packed {
                self.read_packed_position(shape, &spreads, at, rest.is_some(), missing, origin)
            } else if shape.spread.is_some() {
                let index = at - shape.positions;
                let offset = self.argument_index(index, origin);
                let spread = spreads.last()?;
                let positional = shape
                    .tuple_absences
                    .as_ref()
                    .filter(|_| rest.is_none())
                    .and_then(|absences| absences.get(index).copied());
                self.spread_position(spread, offset, missing, origin, |builder| {
                    builder.erase_spread_at(spread, offset, positional, origin)
                })
            } else {
                missing
            };
            args.push(raw);
        }
        if let Some(ty) = rest {
            let array = self.gather_supplied_rest(arity, &positions, &spreads, ty, origin)?;
            args.push(self.erase_supplied(array, ty, Absent::Impossible, origin));
        }
        args.resize(entry.params.len(), undefined);
        let callee = positional.map_or_else(
            || Callee::Direct(entry.name.clone()),
            |call| Callee::Closure { slot: call.slot },
        );
        let answer = self.push(
            OpKind::Call {
                callee,
                args,
                frame: None,
            },
            HirType::Erased,
            origin.clone(),
        );
        self.terminate(Terminator::Return(Some(answer)));
        Some(self.finish(name, params, HirType::Erased, origin.clone(), false))
    }

    fn read_packed_position(
        &mut self,
        shape: &SuppliedShape,
        spreads: &[Spread],
        at: usize,
        rest: bool,
        undefined: ValueId,
        origin: &Origin,
    ) -> ValueId {
        let packed = &spreads[0];
        let index = self.argument_index(at, origin);
        if at < shape.positions {
            return self.read_spread(packed, index, origin);
        }
        let join = self.new_block();
        let result = self.push_block_param(join, HirType::Erased, origin.clone());
        let in_prefix = self.new_block();
        let past_prefix = self.new_block();
        self.branch_before(index, packed.length, in_prefix, past_prefix, origin);
        self.switch_to(in_prefix);
        let value = self.read_spread(packed, index, origin);
        self.terminate(Terminator::Jump {
            target: join,
            args: vec![value],
        });
        self.switch_to(past_prefix);
        let value = if let Some(spread) = spreads.get(1) {
            let offset = self.argument_index_op(BinOp::Sub, index, packed.length, origin);
            self.spread_position(spread, offset, undefined, origin, |builder| {
                let absences = if rest {
                    &[]
                } else {
                    shape.tuple_absences.as_deref().unwrap_or_default()
                };
                builder.erase_foreign_spread_at(spread, offset, absences, origin)
            })
        } else {
            undefined
        };
        self.terminate(Terminator::Jump {
            target: join,
            args: vec![value],
        });
        self.switch_to(join);
        result
    }

    /// Resolve consumed width before looking at the array. Even an ambiguous
    /// value must be left alone when the selected callback ignores it.
    fn consumed_spread_length(
        &mut self,
        call: &PositionalCall,
        prefix: usize,
        origin: &Origin,
    ) -> Option<ValueId> {
        if call.by_arity.is_empty() {
            return None;
        }
        let join = self.new_block();
        let length = self.push_block_param(join, HirType::NUMBER, origin.clone());
        let subject = self.push(
            OpKind::Erase {
                value: ValueId(0),
                absent: Absent::Impossible,
                slots: Absent::Impossible,
            },
            HirType::Erased,
            origin.clone(),
        );
        for (&arity, classes) in &call.by_arity {
            let consumed = self.argument_index(arity.saturating_sub(prefix), origin);
            let cond = self.push(
                OpKind::InstanceOf {
                    value: subject,
                    classes: classes.clone(),
                    test: ClassTest::Class,
                },
                HirType::Bool,
                origin.clone(),
            );
            let next = self.new_block();
            self.terminate(Terminator::Branch {
                cond,
                then_target: join,
                then_args: vec![consumed],
                else_target: next,
                else_args: Vec::new(),
            });
            self.switch_to(next);
        }
        let fallback = self.argument_index(call.fallback.saturating_sub(prefix), origin);
        self.terminate(Terminator::Jump {
            target: join,
            args: vec![fallback],
        });
        self.switch_to(join);
        Some(length)
    }

    fn supplied_spreads(
        &mut self,
        shape: &SuppliedShape,
        spread_limit: Option<ValueId>,
        origin: &Origin,
    ) -> Option<Vec<Spread>> {
        let first = u32::try_from(super::super::UNIFORM_ARGUMENTS).ok()?;
        let mut spreads = Vec::new();
        if shape.packed {
            spreads.push(self.packed_spread(0, origin));
        }
        if let Some((ty, absence)) = &shape.spread {
            let HirType::Managed(ManagedType::Array(element)) = ty else {
                return None;
            };
            let start = if let Some(packed) = spreads.first() {
                packed.length
            } else {
                self.argument_index(shape.positions, origin)
            };
            let array = ValueId(first + u32::try_from(shape.positional_parameters()).ok()?);
            let length = self.push(OpKind::Length(array), HirType::NUMBER, origin.clone());
            let length = spread_limit.map_or(length, |limit| {
                self.argument_index_op(BinOp::Min, length, limit, origin)
            });
            let end = self.argument_index_op(BinOp::Add, start, length, origin);
            spreads.push(Spread {
                array,
                element: (**element).clone(),
                absence: *absence,
                start,
                end,
                length,
            });
        }
        Some(spreads)
    }

    fn packed_spread(&mut self, prefix: usize, origin: &Origin) -> Spread {
        let array = ValueId(u32::try_from(super::super::UNIFORM_ARGUMENTS).expect("prefix fits"));
        let length = self.push(OpKind::Length(array), HirType::NUMBER, origin.clone());
        let start = self.argument_index(prefix, origin);
        let end = if prefix == 0 {
            length
        } else {
            self.argument_index_op(BinOp::Add, start, length, origin)
        };
        Spread {
            array,
            element: HirType::Erased,
            absence: SpreadAbsence::Uniform(Absent::Impossible),
            start,
            end,
            length,
        }
    }

    /// Read one position of a borrowed spread, including the undefined value
    /// of an omitted argument. The Java callback face emits this same body.
    pub(super) fn supplied_spread_reader(
        &mut self,
        name: String,
        ty: &HirType,
        absence: SpreadAbsence,
        tuple_absences: &[Absent],
        origin: &Origin,
    ) -> Option<Func> {
        let HirType::Managed(ManagedType::Array(element)) = ty else {
            return None;
        };
        let params = [("array", ty.clone()), ("offset", HirType::NUMBER)]
            .into_iter()
            .map(|(name, ty)| Param {
                name: name.to_owned(),
                ty,
                origin: origin.clone(),
                shape: ParamShape::Ordinary,
                known: super::Facts::TOP,
                written: None,
            })
            .collect::<Vec<_>>();
        for (index, param) in params.iter().enumerate() {
            self.push(
                OpKind::Param(u32::try_from(index).ok()?),
                param.ty.clone(),
                origin.clone(),
            );
        }
        self.returns = HirType::Erased;
        let array = ValueId(0);
        let end = self.push(OpKind::Length(array), HirType::NUMBER, origin.clone());
        let start = self.argument_index(0, origin);
        let spread = Spread {
            array,
            element: (**element).clone(),
            absence,
            start,
            end,
            length: end,
        };
        let undefined = self.push(OpKind::ConstUndefined, HirType::Erased, origin.clone());
        let offset = ValueId(1);
        let answer = self.spread_position(&spread, offset, undefined, origin, |builder| {
            builder.erase_foreign_spread_at(&spread, offset, tuple_absences, origin)
        });
        self.terminate(Terminator::Return(Some(answer)));
        Some(self.finish(name, params, HirType::Erased, origin.clone(), false))
    }

    fn spread_position(
        &mut self,
        spread: &Spread,
        offset: ValueId,
        undefined: ValueId,
        origin: &Origin,
        read: impl FnOnce(&mut Self) -> ValueId,
    ) -> ValueId {
        let join = self.new_block();
        let answer = self.push_block_param(join, HirType::Erased, origin.clone());
        let found = self.new_block();
        let missing = self.new_block();
        self.branch_before(offset, spread.length, found, missing, origin);
        self.switch_to(found);
        let read = read(self);
        self.terminate(Terminator::Jump {
            target: join,
            args: vec![read],
        });
        self.switch_to(missing);
        self.terminate(Terminator::Jump {
            target: join,
            args: vec![undefined],
        });
        self.switch_to(join);
        answer
    }

    fn gather_supplied_rest(
        &mut self,
        from: usize,
        positions: &[ValueId],
        spreads: &[Spread],
        ty: &HirType,
        origin: &Origin,
    ) -> Option<ValueId> {
        let HirType::Managed(ManagedType::Array(element)) = ty else {
            return None;
        };
        let zero = self.argument_index(0, origin);
        let first = self.argument_index(from, origin);
        let length = if let Some(spread) = spreads.last() {
            let remaining = self.argument_index_op(BinOp::Sub, spread.end, first, origin);
            self.argument_index_op(BinOp::Max, zero, remaining, origin)
        } else {
            self.argument_index(positions.len().saturating_sub(from), origin)
        };
        let fixed = positions
            .iter()
            .skip(from)
            .map(|&raw| self.unerase_supplied(raw, element, origin))
            .collect();
        let array = self.gather_rest_positions(ty.clone(), length, fixed, origin);
        for spread in spreads {
            self.copy_spread_rest(array, first, spread, element, origin);
        }
        Some(array)
    }

    fn copy_spread_rest(
        &mut self,
        array: ValueId,
        first: ValueId,
        spread: &Spread,
        element: &HirType,
        origin: &Origin,
    ) {
        let start = self.argument_index_op(BinOp::Max, first, spread.start, origin);
        let head = self.new_block();
        let copy = self.new_block();
        let done = self.new_block();
        let at = self.push_block_param(head, HirType::NUMBER, origin.clone());
        self.terminate(Terminator::Jump {
            target: head,
            args: vec![start],
        });
        self.switch_to(head);
        self.branch_before(at, spread.end, copy, done, origin);
        self.switch_to(copy);
        let offset = self.argument_index_op(BinOp::Sub, at, spread.start, origin);
        let value = if &spread.element == element {
            self.read_spread(spread, offset, origin)
        } else {
            let raw = self.erase_spread_at(spread, offset, None, origin);
            self.unerase_supplied(raw, element, origin)
        };
        let index = self.argument_index_op(BinOp::Sub, at, first, origin);
        self.store_rest_element(array, index, value, origin);
        let one = self.argument_index(1, origin);
        let next = self.argument_index_op(BinOp::Add, at, one, origin);
        self.terminate(Terminator::Jump {
            target: head,
            args: vec![next],
        });
        self.switch_to(done);
    }

    fn read_spread(&mut self, spread: &Spread, index: ValueId, origin: &Origin) -> ValueId {
        let undefined = spread.absence == SpreadAbsence::Uniform(Absent::Undefined);
        let value = self.read_spread_payload(spread, index, undefined, origin);
        if spread.absence == SpreadAbsence::Ambiguous {
            let null = self.push(OpKind::ConstNull, spread.element.clone(), origin.clone());
            let present = self.push(
                OpKind::Binary {
                    op: BinOp::Ne,
                    lhs: value,
                    rhs: null,
                },
                HirType::Bool,
                origin.clone(),
            );
            self.require_argument(present, |builder| {
                builder.reject_argument(
                    "a supplied spread whose pointer storage cannot distinguish null from undefined (#488)",
                    origin,
                );
            });
        }
        value
    }

    /// A spread is read by iteration, so a hole in it is `undefined`. Where
    /// the slot read admits `undefined` (`undefined`), the read is marked so a
    /// hole answers it (`hir::holes`); elsewhere a hole stops at the read by
    /// name.
    fn read_spread_payload(
        &mut self,
        spread: &Spread,
        index: ValueId,
        undefined: bool,
        origin: &Origin,
    ) -> ValueId {
        let read = self.push(
            OpKind::ArrayGet {
                array: spread.array,
                index,
                checked: true,
            },
            spread.element.clone(),
            origin.clone(),
        );
        if !undefined
            || !tags::payload_is_a_reference(&spread.element)
            || spread.element.counting().is_some()
        {
            return read;
        }
        self.runtime_call(
            crate::hir::holes::HOLE_READ,
            vec![read],
            spread.element.clone(),
            origin.clone(),
        )
    }

    fn erase_spread_at(
        &mut self,
        spread: &Spread,
        offset: ValueId,
        positional: Option<Absent>,
        origin: &Origin,
    ) -> ValueId {
        let (value, absence) = match (spread.absence, positional) {
            (SpreadAbsence::Ambiguous, Some(absence)) | (SpreadAbsence::Uniform(absence), _) => (
                self.read_spread_payload(spread, offset, absence == Absent::Undefined, origin),
                absence,
            ),
            (SpreadAbsence::Ambiguous, None) => {
                (self.read_spread(spread, offset, origin), Absent::Impossible)
            }
            // No stored element is a null pointer, so the erase's meaning
            // for one is moot; it keeps `undefined`'s, as it always had.
            (SpreadAbsence::Excluded, _) => (
                self.read_spread_payload(spread, offset, false, origin),
                Absent::Undefined,
            ),
        };
        self.erase_supplied(value, &spread.element, absence, origin)
    }

    fn erase_foreign_spread_at(
        &mut self,
        spread: &Spread,
        offset: ValueId,
        tuple_absences: &[Absent],
        origin: &Origin,
    ) -> ValueId {
        if spread.absence != SpreadAbsence::Ambiguous || tuple_absences.is_empty() {
            return self.erase_spread_at(spread, offset, None, origin);
        }
        let join = self.new_block();
        let result = self.push_block_param(join, HirType::Erased, origin.clone());
        for (index, &absence) in tuple_absences.iter().enumerate() {
            let index = self.argument_index(index, origin);
            let cond = self.push(
                OpKind::Binary {
                    op: BinOp::Eq,
                    lhs: offset,
                    rhs: index,
                },
                HirType::Bool,
                origin.clone(),
            );
            let matching = self.new_block();
            let next = self.new_block();
            self.terminate(Terminator::Branch {
                cond,
                then_target: matching,
                then_args: Vec::new(),
                else_target: next,
                else_args: Vec::new(),
            });
            self.switch_to(matching);
            let raw = self.erase_spread_at(spread, offset, Some(absence), origin);
            self.terminate(Terminator::Jump {
                target: join,
                args: vec![raw],
            });
            self.switch_to(next);
        }
        let raw = self.erase_spread_at(spread, offset, None, origin);
        self.terminate(Terminator::Jump {
            target: join,
            args: vec![raw],
        });
        self.switch_to(join);
        result
    }

    /// Snapshot one spread before a later spread expression can mutate it.
    /// Tag each source's single pointer absence before concatenating arrays
    /// with different pointer meanings.
    pub(super) fn snapshot_erased_spread(
        &mut self,
        array: ValueId,
        element: &HirType,
        absence: SpreadAbsence,
        origin: &Origin,
    ) -> ValueId {
        let start = self.argument_index(0, origin);
        let length = self.push(OpKind::Length(array), HirType::NUMBER, origin.clone());
        let spread = Spread {
            array,
            element: element.clone(),
            absence,
            start,
            end: length,
            length,
        };
        let copy = self.gather_rest_positions(packed_arguments_type(), length, Vec::new(), origin);
        self.copy_spread_rest(copy, start, &spread, &HirType::Erased, origin);
        copy
    }

    fn erase_supplied(
        &mut self,
        value: ValueId,
        ty: &HirType,
        absent: Absent,
        origin: &Origin,
    ) -> ValueId {
        if *ty == HirType::Erased {
            return value;
        }
        self.push(
            OpKind::Erase {
                value,
                absent,
                slots: Absent::Impossible,
            },
            HirType::Erased,
            origin.clone(),
        )
    }

    fn unerase_supplied(&mut self, raw: ValueId, ty: &HirType, origin: &Origin) -> ValueId {
        if *ty == HirType::Erased {
            raw
        } else {
            self.push(OpKind::unerase(raw), ty.clone(), origin.clone())
        }
    }

    fn argument_index(&mut self, index: usize, origin: &Origin) -> ValueId {
        #[allow(clippy::cast_precision_loss)]
        let index = index as f64;
        self.push(OpKind::ConstFloat(index), HirType::NUMBER, origin.clone())
    }

    fn argument_index_op(
        &mut self,
        op: BinOp,
        lhs: ValueId,
        rhs: ValueId,
        origin: &Origin,
    ) -> ValueId {
        self.push(
            OpKind::Binary { op, lhs, rhs },
            HirType::NUMBER,
            origin.clone(),
        )
    }

    fn branch_before(
        &mut self,
        lhs: ValueId,
        rhs: ValueId,
        then_target: crate::hir::BlockId,
        else_target: crate::hir::BlockId,
        origin: &Origin,
    ) {
        let cond = self.push(
            OpKind::Binary {
                op: BinOp::Lt,
                lhs,
                rhs,
            },
            HirType::Bool,
            origin.clone(),
        );
        self.terminate(Terminator::Branch {
            cond,
            then_target,
            then_args: Vec::new(),
            else_target,
            else_args: Vec::new(),
        });
    }
}

pub(super) struct Plan {
    pub(super) needed: bool,
    pub(super) binds_defaults: bool,
    leading: usize,
    inputs: Vec<Input>,
}

struct Input {
    source: Option<NodeId>,
    initializer: Option<NodeId>,
    delegated: bool,
    wanted: HirType,
    numeric: HirType,
    absent: Absent,
    known: super::Facts,
    bigint_range: Option<(i128, i128)>,
}

impl Input {
    fn narrowed(&self) -> bool {
        matches!(
            self.numeric,
            HirType::Int { .. } | HirType::Float { bits: 32 }
        ) || (matches!(self.numeric, HirType::Float { .. }) && self.known != super::Facts::TOP)
            || self.bigint_range.is_some()
    }
}

/// A native spelling is a store contract even when lowering keeps the body
/// input as `number`. Use it to build guards, never to seed the raw parameter.
#[allow(clippy::cast_precision_loss)]
fn numeric_contract(parameter: &Param, wanted: &HirType) -> (HirType, super::Facts) {
    if matches!(wanted, HirType::Float { .. } | HirType::Int { .. })
        && let Some(kind) = parameter.written
    {
        let known = kind
            .range_on(native::Targets::ALL)
            .map_or(super::Facts::TOP, |(lo, hi)| {
                super::Facts::new(lo as f64, hi as f64, true, false, false)
            });
        (
            kind.width_on(native::Targets::ALL),
            parameter.known.narrow(known),
        )
    } else {
        (wanted.clone(), parameter.known)
    }
}

pub(super) fn primitive(ty: &HirType) -> bool {
    matches!(
        ty,
        HirType::Float { .. }
            | HirType::Int { .. }
            | HirType::Bool
            | HirType::BigInt
            | HirType::Managed(
                ManagedType::BoxedBigInt | ManagedType::String | ManagedType::Symbol
            )
    )
}

impl FuncBuilder<'_> {
    fn uniform_owner(&self, info: &ClosureInfo) -> Option<NodeId> {
        match info.source {
            ClosureSource::Authored => Some(info.node),
            ClosureSource::Function | ClosureSource::Method { .. } => {
                Some(self.implementation_of(info.node))
            }
            _ => None,
        }
    }

    pub(super) fn closure_has_array_rest(&self, info: &ClosureInfo) -> bool {
        self.uniform_owner(info).is_some_and(|owner| {
            self.parameters_declared_by(owner)
                .iter()
                .any(|&(ty, _, rest)| {
                    rest && ty.and_then(|ty| self.fixed_arity_positions(ty)).is_none()
                })
        })
    }

    pub(super) fn uniform_input_plan(&self, body: &Func, info: &ClosureInfo) -> Plan {
        let declarations = self.uniform_declarations(info);
        let bound_absences = self.uniform_bound_absences(info);
        let owns_defaults = self
            .uniform_owner(info)
            .is_some_and(|owner| self.owns_parameter_defaults(owner));
        let leading = if info.reads_this {
            super::super::UNIFORM_ARGUMENTS
        } else {
            1
        };
        let inputs: Vec<_> = body.params[leading..]
            .iter()
            .enumerate()
            .map(|(position, parameter)| {
                let declaration = declarations.get(position).copied();
                let source = declaration.and_then(|declaration| self.parameter_name(declaration));
                let initializer = declaration.and_then(|declaration| self.default_of(declaration));
                let delegated = initializer.is_some() && owns_defaults;
                let wanted = if delegated {
                    source
                        .and_then(|source| self.type_of(source))
                        .unwrap_or_else(|| parameter.ty.clone())
                } else {
                    parameter.ty.clone()
                };
                let absent = source.map_or_else(
                    || {
                        if tags::payload_is_a_reference(&wanted) {
                            bound_absences
                                .get(position)
                                .copied()
                                .unwrap_or(Absent::Impossible)
                        } else {
                            Absent::Impossible
                        }
                    },
                    |source| self.absence_at_excluding(source, &wanted, false),
                );
                let bigint_range = (wanted == HirType::BigInt)
                    .then(|| parameter.written?.range_on(native::Targets::ALL))
                    .flatten();
                let (numeric, known) = numeric_contract(parameter, &wanted);
                Input {
                    source,
                    initializer,
                    delegated,
                    wanted,
                    numeric,
                    absent,
                    known,
                    bigint_range,
                }
            })
            .collect();
        let binds_defaults =
            !owns_defaults && inputs.iter().any(|input| input.initializer.is_some());
        Plan {
            needed: binds_defaults || inputs.iter().any(|input| primitive(&input.wanted)),
            binds_defaults,
            leading,
            inputs,
        }
    }

    fn uniform_bound_absences(&self, info: &ClosureInfo) -> Vec<Absent> {
        if info.source != ClosureSource::Bound {
            return Vec::new();
        }
        let Some(super::TypeKind::Function(signature)) = self
            .snapshot
            .node_types
            .get(&info.node)
            .and_then(|ty| self.snapshot.types.get(ty.0 as usize))
            .map(|record| &record.kind)
        else {
            return Vec::new();
        };
        self.snapshot
            .signatures
            .get(signature.0 as usize)
            .and_then(|signature| self.bound_parameter_types(info.node, signature).ok())
            .unwrap_or_default()
            .into_iter()
            .map(|(_, ty)| super::absent_of_result(self.snapshot, ty))
            .collect()
    }

    /// A bound body forwards its own parameters without a source argument
    /// node. The `bind` expression's function type cannot say which absence a
    /// null string/symbol pointer carries; its positional parameter type can.
    pub(super) fn erase_bound_inputs(&mut self, info: &ClosureInfo, args: &mut [ValueId]) {
        for (argument, absent) in args.iter_mut().zip(self.uniform_bound_absences(info)) {
            let ty = &self.values[argument.0 as usize].ty;
            if primitive(ty) && tags::payload_is_a_reference(ty) && absent != Absent::Impossible {
                *argument = self.push(
                    OpKind::Erase {
                        value: *argument,
                        absent,
                        slots: Absent::Impossible,
                    },
                    HirType::Erased,
                    self.origin(info.node),
                );
            }
        }
    }

    /// Align the source declarations with the actual positional body ABI.
    /// A fixed tuple rest expands to several inputs, all from the same
    /// declaration; it cannot have an initializer or a later parameter.
    fn uniform_declarations(&self, info: &ClosureInfo) -> Vec<NodeId> {
        let Some(owner) = self.uniform_owner(info) else {
            return Vec::new();
        };
        let mut declarations = Vec::new();
        for parameter in super::parameters_of(self, owner) {
            let Some(name) = self.parameter_name(parameter) else {
                continue;
            };
            if self.annotates_this(name) {
                continue;
            }
            let rest = self
                .children(parameter)
                .into_iter()
                .any(|child| self.kind_of(child) == Some(syntax::DOT_DOT_DOT_TOKEN));
            let count = if rest {
                self.snapshot
                    .node_types
                    .get(&name)
                    .copied()
                    .and_then(|ty| self.fixed_arity_positions(ty))
                    .map_or(1, |positions| positions.len())
            } else {
                1
            };
            declarations.extend(std::iter::repeat_n(parameter, count));
        }
        declarations
    }

    fn parameter_name(&self, declaration: NodeId) -> Option<NodeId> {
        self.children(declaration).into_iter().find(|child| {
            matches!(
                self.kind_of(*child),
                Some(
                    syntax::IDENTIFIER
                        | syntax::ARRAY_BINDING_PATTERN
                        | syntax::OBJECT_BINDING_PATTERN
                )
            )
        })
    }

    pub(super) fn uniform_entry(
        &mut self,
        name: String,
        body: &Func,
        (params, values): (Vec<Param>, Vec<Op>),
        (info, plan): (&ClosureInfo, &Plan),
        result_absent: Absent,
    ) -> Result<Func, Diagnostic> {
        self.values = values;
        self.returns = HirType::Erased;
        self.in_closure = true;
        let receiver = ValueId(0);
        let binds_defaults = plan.binds_defaults;
        if binds_defaults {
            self.this = Some(receiver);
            self.bind_own_name(info.node, receiver);
            self.bind_captures(receiver, info, &body.origin)?;
        }
        let leading = plan.leading;
        let mut args = vec![receiver];
        if info.reads_this {
            let this = ValueId(u32::try_from(super::super::UNIFORM_THIS).unwrap_or(u32::MAX));
            args.push(this);
            if binds_defaults {
                self.this = Some(if matches!(info.source, ClosureSource::Method { .. }) {
                    self.this_absence = Absent::Undefined;
                    self.receive_method_this(info.node, this)?
                } else {
                    self.receive_this(info.node, this)?
                });
            }
        }
        let default_owner = if binds_defaults {
            self.uniform_owner(info)
        } else {
            None
        };
        for (position, parameter) in body.params[leading..].iter().enumerate() {
            let raw = ValueId(
                u32::try_from(position + super::super::UNIFORM_ARGUMENTS).unwrap_or(u32::MAX),
            );
            let input = &plan.inputs[position];
            let source = input.source;
            let at = source.unwrap_or(info.node);
            let lower = |this: &mut Self| this.uniform_value(raw, input, parameter, at, &body.name);
            let value = if let Some((initializer, owner)) = input.initializer.zip(default_owner) {
                self.with_caller_filled_default(initializer, owner, lower)?
            } else {
                lower(self)?
            };
            args.push(value);
            if binds_defaults
                && parameter.shape != ParamShape::Rest
                && let Some(source) = source
                && self.kind_of(source) == Some(syntax::IDENTIFIER)
                && let Some(symbol) = self.node(source).symbol
            {
                let value = self.open_cell(symbol.0, value, source);
                self.bindings.insert(symbol.0, value);
            }
        }
        if binds_defaults {
            self.forward_uniform_bindings(body, plan, &mut args)?;
        }
        let answered = self.push(
            OpKind::Call {
                callee: Callee::Direct(body.name.clone()),
                args,
                frame: None,
            },
            body.return_type.clone(),
            body.origin.clone(),
        );
        let answer = match &body.return_type {
            HirType::Erased => answered,
            ty if matches!(ty, HirType::Void | HirType::Never) || !super::result_crosses(ty) => {
                self.push(OpKind::ConstUndefined, HirType::Erased, body.origin.clone())
            }
            _ => self.push(
                OpKind::Erase {
                    value: answered,
                    absent: result_absent,
                    slots: Absent::Impossible,
                },
                HirType::Erased,
                body.origin.clone(),
            ),
        };
        self.terminate(Terminator::Return(Some(answer)));
        Ok(self.finish(name, params, HirType::Erased, body.origin.clone(), false))
    }

    fn uniform_value(
        &mut self,
        raw: ValueId,
        input: &Input,
        parameter: &Param,
        at: NodeId,
        body: &str,
    ) -> Result<ValueId, Diagnostic> {
        let selected = if input.narrowed() && !input.delegated {
            if let Some(initializer) = input.initializer {
                self.bind_parameter_default(raw, initializer, &HirType::Erased)?
            } else {
                raw
            }
        } else {
            raw
        };
        let checked = self.check_uniform_primitive(
            selected,
            input,
            input.initializer.is_some() && (input.delegated || !input.narrowed()),
            &self.origin(at),
            (body, &parameter.name),
        );
        if input.delegated {
            // The existing parameter entry owns the initializer and its cells.
            return Ok(raw);
        }
        if let Some(checked) = checked {
            // Keep the checked value as the conversion's input. In particular
            // a float32 body's number slot retains its rounded provenance when
            // the store validator looks through this final representation step.
            return Ok(self.push(
                OpKind::Convert(checked),
                parameter.ty.clone(),
                parameter.origin.clone(),
            ));
        }
        if let Some(initializer) = input.initializer {
            self.bind_parameter_default(raw, initializer, &input.wanted)
        } else if parameter.ty == HirType::Erased {
            Ok(raw)
        } else {
            Ok(self.push(
                OpKind::unerase(raw),
                parameter.ty.clone(),
                parameter.origin.clone(),
            ))
        }
    }

    fn forward_uniform_bindings(
        &mut self,
        body: &Func,
        plan: &Plan,
        args: &mut [ValueId],
    ) -> Result<(), Diagnostic> {
        // A later initializer may assign an earlier parameter. Hand the
        // body the final binding, rather than its value at first binding.
        for (position, parameter) in body.params[plan.leading..].iter().enumerate() {
            if parameter.shape == ParamShape::Rest {
                continue;
            }
            if let Some(source) = plan.inputs[position].source
                && self.kind_of(source) == Some(syntax::IDENTIFIER)
                && let Some(symbol) = self.node(source).symbol
                && let Some(bound) = self.lookup_binding(symbol.0)
            {
                args[plan.leading + position] =
                    self.read_cell(symbol.0, bound, source)?.unwrap_or(bound);
            }
        }
        Ok(())
    }

    fn check_uniform_primitive(
        &mut self,
        raw: ValueId,
        input: &Input,
        defaulted: bool,
        origin: &Origin,
        names: (&str, &str),
    ) -> Option<ValueId> {
        let ty = &input.wanted;
        let absent = input.absent;
        let primary = match ty {
            HirType::Float { .. } | HirType::Int { .. } => tags::NUMBER,
            HirType::Bool => tags::BOOLEAN,
            HirType::BigInt | HirType::Managed(ManagedType::BoxedBigInt) => tags::BIGINT,
            HirType::Managed(ManagedType::String) => tags::STRING,
            HirType::Managed(ManagedType::Symbol) => tags::SYMBOL,
            // Reference storage/layout admission is separately scoped. An
            // OBJECT tag is deliberately not claimed as proof of storage here.
            _ => return None,
        };
        let unsigned = HirType::Int {
            bits: 32,
            signed: false,
        };
        let tag = self.push(
            OpKind::TagOf { value: raw },
            unsigned.clone(),
            origin.clone(),
        );
        let accepted = self.new_block();
        let narrowed = input.narrowed();
        let numeric = if narrowed { self.new_block() } else { accepted };
        let mut allowed = vec![(primary, numeric)];
        if defaulted || absent == Absent::Undefined {
            allowed.push((tags::UNDEFINED, accepted));
        }
        if absent == Absent::Null {
            allowed.push((tags::NULL, accepted));
        }
        for (candidate, target) in allowed {
            let next = self.new_block();
            let expected = self.push(
                OpKind::ConstInt(i128::from(candidate)),
                unsigned.clone(),
                origin.clone(),
            );
            let condition = self.push(
                OpKind::Binary {
                    op: BinOp::Eq,
                    lhs: tag,
                    rhs: expected,
                },
                HirType::Bool,
                origin.clone(),
            );
            self.terminate(Terminator::Branch {
                cond: condition,
                then_target: target,
                then_args: Vec::new(),
                else_target: next,
                else_args: Vec::new(),
            });
            self.switch_to(next);
        }
        self.uniform_mismatch(names, origin);
        let checked = if narrowed {
            self.switch_to(numeric);
            let checked = if let Some(range) = input.bigint_range {
                self.check_uniform_bigint(raw, range, names, origin)
            } else {
                self.check_uniform_numeric(raw, &input.numeric, input.known, names, origin)
            };
            self.terminate(Terminator::Jump {
                target: accepted,
                args: Vec::new(),
            });
            Some(checked)
        } else {
            None
        };
        self.switch_to(accepted);
        // A default/absence arm bypasses the numeric checks. Only return a
        // checked SSA value when its definition dominates every admitted arm.
        if defaulted || absent != Absent::Impossible {
            None
        } else {
            checked
        }
    }

    fn check_uniform_numeric(
        &mut self,
        raw: ValueId,
        ty: &HirType,
        known: super::Facts,
        names: (&str, &str),
        origin: &Origin,
    ) -> ValueId {
        let mut number = self.push(OpKind::unerase(raw), HirType::NUMBER, origin.clone());
        match ty {
            HirType::Int { bits, signed } => {
                let truncated = self.push(
                    OpKind::Unary {
                        op: UnOp::Trunc,
                        operand: number,
                    },
                    HirType::NUMBER,
                    origin.clone(),
                );
                self.require_uniform_comparison((BinOp::Eq, number, truncated), names, origin);
                number = truncated;
                let end = 2_f64.powi(i32::from(*bits) - i32::from(*signed));
                let start = if *signed { -end } else { 0.0 };
                for (op, limit) in [(BinOp::Ge, start), (BinOp::Lt, end)] {
                    let bound =
                        self.push(OpKind::ConstFloat(limit), HirType::NUMBER, origin.clone());
                    self.require_uniform_comparison((op, number, bound), names, origin);
                }
                self.require_uniform_nonnegative_zero(number, names, origin);
                // The check rejects -0; +0 preserves every accepted value and
                // lets the existing number analysis carry that fact onward.
                let zero = self.push(OpKind::ConstFloat(0.0), HirType::NUMBER, origin.clone());
                number = self.push(
                    OpKind::Binary {
                        op: BinOp::Add,
                        lhs: number,
                        rhs: zero,
                    },
                    HirType::NUMBER,
                    origin.clone(),
                );
            }
            HirType::Float { bits: 32 } => {
                let rounded = self.push(OpKind::Convert(number), ty.clone(), origin.clone());
                let widened = self.push(OpKind::Convert(rounded), HirType::NUMBER, origin.clone());
                let equal = self.push(
                    OpKind::Binary {
                        op: BinOp::Eq,
                        lhs: number,
                        rhs: widened,
                    },
                    HirType::Bool,
                    origin.clone(),
                );
                let accepted = self.new_block();
                let nan = self.new_block();
                self.terminate(Terminator::Branch {
                    cond: equal,
                    then_target: accepted,
                    then_args: Vec::new(),
                    else_target: nan,
                    else_args: Vec::new(),
                });
                self.switch_to(nan);
                self.require_uniform_comparison((BinOp::Ne, number, number), names, origin);
                self.terminate(Terminator::Jump {
                    target: accepted,
                    args: Vec::new(),
                });
                self.switch_to(accepted);
                number = widened;
            }
            _ => {}
        }
        self.check_uniform_number(number, known, names, origin);
        number
    }

    fn check_uniform_bigint(
        &mut self,
        raw: ValueId,
        (lo, hi): (i128, i128),
        names: (&str, &str),
        origin: &Origin,
    ) -> ValueId {
        let number = self.push(OpKind::unerase(raw), HirType::BigInt, origin.clone());
        for (op, limit) in [(BinOp::Ge, lo), (BinOp::Le, hi)] {
            let bound = self.push(OpKind::ConstInt(limit), HirType::BigInt, origin.clone());
            self.require_uniform_comparison((op, number, bound), names, origin);
        }
        number
    }

    fn require_uniform_comparison(
        &mut self,
        (op, lhs, rhs): (BinOp, ValueId, ValueId),
        names: (&str, &str),
        origin: &Origin,
    ) {
        let valid = self.push(
            OpKind::Binary { op, lhs, rhs },
            HirType::Bool,
            origin.clone(),
        );
        self.require_uniform(valid, names, origin);
    }

    fn require_uniform_nonnegative_zero(
        &mut self,
        number: ValueId,
        names: (&str, &str),
        origin: &Origin,
    ) {
        let one = self.push(OpKind::ConstFloat(1.0), HirType::NUMBER, origin.clone());
        let reciprocal = self.push(
            OpKind::Binary {
                op: BinOp::Div,
                lhs: one,
                rhs: number,
            },
            HirType::NUMBER,
            origin.clone(),
        );
        let minus_infinity = self.push(
            OpKind::ConstFloat(f64::NEG_INFINITY),
            HirType::NUMBER,
            origin.clone(),
        );
        self.require_uniform_comparison((BinOp::Ne, reciprocal, minus_infinity), names, origin);
    }

    fn check_uniform_number(
        &mut self,
        number: ValueId,
        known: super::Facts,
        names: (&str, &str),
        origin: &Origin,
    ) {
        if known == super::Facts::TOP {
            return;
        }
        // A declared bound may still admit NaN. It lies outside the interval,
        // so preserve that arm independently of the ordered comparisons.
        let accepted = known.maybe_nan.then(|| self.new_block());
        if let Some(accepted) = accepted {
            let valid = self.push(
                OpKind::Binary {
                    op: BinOp::Eq,
                    lhs: number,
                    rhs: number,
                },
                HirType::Bool,
                origin.clone(),
            );
            let numeric = self.new_block();
            self.terminate(Terminator::Branch {
                cond: valid,
                then_target: numeric,
                then_args: Vec::new(),
                else_target: accepted,
                else_args: Vec::new(),
            });
            self.switch_to(numeric);
        } else {
            self.require_uniform_comparison((BinOp::Eq, number, number), names, origin);
        }
        if known.lo > known.hi {
            // A NaN-only fact has no numeric member. Its NaN arm above is
            // still admitted, but no ordered value may reach the body.
            let valid = self.push(OpKind::ConstBool(false), HirType::Bool, origin.clone());
            self.require_uniform(valid, names, origin);
        } else {
            for (op, bound, unbounded) in [
                (BinOp::Ge, known.lo, f64::NEG_INFINITY),
                (BinOp::Le, known.hi, f64::INFINITY),
            ] {
                // Only the outward-facing infinity is unconstrained. A
                // singleton infinity must still enforce its other side.
                if bound.to_bits() == unbounded.to_bits() {
                    continue;
                }
                let limit = self.push(OpKind::ConstFloat(bound), HirType::NUMBER, origin.clone());
                self.require_uniform_comparison((op, number, limit), names, origin);
            }
        }
        if known.whole {
            let truncated = self.push(
                OpKind::Unary {
                    op: UnOp::Trunc,
                    operand: number,
                },
                HirType::NUMBER,
                origin.clone(),
            );
            self.require_uniform_comparison((BinOp::Eq, number, truncated), names, origin);
        }
        if !known.maybe_negative_zero {
            self.require_uniform_nonnegative_zero(number, names, origin);
        }
        if let Some(accepted) = accepted {
            self.terminate(Terminator::Jump {
                target: accepted,
                args: Vec::new(),
            });
            self.switch_to(accepted);
        }
    }

    fn require_uniform(&mut self, condition: ValueId, names: (&str, &str), origin: &Origin) {
        self.require_argument(condition, |builder| builder.uniform_mismatch(names, origin));
    }

    fn require_argument(&mut self, condition: ValueId, reject: impl FnOnce(&mut Self)) {
        let good = self.new_block();
        let bad = self.new_block();
        self.terminate(Terminator::Branch {
            cond: condition,
            then_target: good,
            then_args: Vec::new(),
            else_target: bad,
            else_args: Vec::new(),
        });
        self.switch_to(bad);
        reject(self);
        self.switch_to(good);
    }

    fn uniform_mismatch(&mut self, (body, parameter): (&str, &str), origin: &Origin) {
        self.reject_argument(
            format!("calling `{body}` through an erased signature with an argument not admitted by parameter `{parameter}`"),
            origin,
        );
    }

    fn reject_argument(
        &mut self,
        message: impl Into<nts_semantic_schema::JsText>,
        origin: &Origin,
    ) {
        let reason = self.push(
            OpKind::ConstString(message.into()),
            HirType::Managed(ManagedType::String),
            origin.clone(),
        );
        self.runtime_call("nts_refused", vec![reason], HirType::Void, origin.clone());
        self.terminate(Terminator::Unreachable);
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Facts, LoweringSnapshot};
    use super::*;
    use crate::hir::BlockId;
    use nts_diagnostics::{Location, SourceId, Span};
    use nts_semantic_schema::SemanticSnapshot;

    fn with_guard<R>(known: Facts, inspect: impl FnOnce(&FuncBuilder<'_>) -> R) -> R {
        let snapshot = SemanticSnapshot::default();
        let lowering = LoweringSnapshot::new(&snapshot);
        let mut builder = FuncBuilder::probe(&lowering);
        let origin = Origin::source(Location {
            file: SourceId(0),
            span: Span::new(0, 1),
        });
        let number = builder.push(OpKind::Param(0), HirType::NUMBER, origin.clone());
        builder.check_uniform_number(number, known, ("body", "number"), &origin);
        inspect(&builder)
    }

    // Execute the emitted guard's branches. This evaluates HIR operations,
    // rather than reimplementing the interval predicate under test.
    #[allow(clippy::float_cmp, reason = "HIR Eq and Ne use exact IEEE comparisons")]
    fn admits(builder: &FuncBuilder<'_>, input: f64) -> bool {
        fn number(builder: &FuncBuilder<'_>, value: ValueId, input: f64) -> f64 {
            match builder.values[value.0 as usize].kind {
                OpKind::Param(0) => input,
                OpKind::ConstFloat(value) => value,
                OpKind::Unary {
                    op: UnOp::Trunc,
                    operand,
                } => number(builder, operand, input).trunc(),
                OpKind::Binary {
                    op: BinOp::Div,
                    lhs,
                    rhs,
                } => number(builder, lhs, input) / number(builder, rhs, input),
                ref other => panic!("unexpected guard number: {other:?}"),
            }
        }
        let mut block = BlockId(0);
        for _ in 0..=builder.blocks.len() {
            match &builder.blocks[block.0 as usize].terminator {
                None => return true,
                Some(Terminator::Unreachable) => return false,
                Some(Terminator::Jump { target, args }) => {
                    assert_eq!(args.as_slice(), []);
                    block = *target;
                }
                Some(Terminator::Branch {
                    cond,
                    then_target,
                    else_target,
                    ..
                }) => {
                    let valid = match builder.values[cond.0 as usize].kind {
                        OpKind::ConstBool(valid) => valid,
                        OpKind::Binary { op, lhs, rhs } => {
                            let lhs = number(builder, lhs, input);
                            let rhs = number(builder, rhs, input);
                            match op {
                                BinOp::Eq => lhs == rhs,
                                BinOp::Ne => lhs != rhs,
                                BinOp::Ge => lhs >= rhs,
                                BinOp::Le => lhs <= rhs,
                                other => panic!("unexpected guard comparison: {other:?}"),
                            }
                        }
                        ref other => panic!("unexpected guard condition: {other:?}"),
                    };
                    block = if valid { *then_target } else { *else_target };
                }
                other => panic!("unexpected guard terminator: {other:?}"),
            }
        }
        panic!("a uniform guard must be acyclic");
    }

    #[test]
    fn nan_only_uniform_guard_admits_no_number() {
        with_guard(Facts::constant(f64::NAN), |guard| {
            assert!(admits(guard, f64::NAN));
            for input in [f64::NEG_INFINITY, -1.0, -0.0, 0.0, 0.5, 1.0, f64::INFINITY] {
                assert!(!admits(guard, input), "admitted {input:?}");
            }
        });
    }

    #[test]
    fn uniform_guard_preserves_infinite_endpoints() {
        for expected in [f64::NEG_INFINITY, f64::INFINITY] {
            with_guard(Facts::constant(expected), |guard| {
                assert!(admits(guard, expected));
                for input in [f64::NEG_INFINITY, -1.0, 0.0, 1.0, f64::INFINITY, f64::NAN] {
                    assert_eq!(
                        admits(guard, input),
                        input.to_bits() == expected.to_bits(),
                        "{expected:?}: {input:?}"
                    );
                }
            });
        }
    }

    #[test]
    fn uniform_guard_checks_finite_bounds_nan_wholeness_and_zero() {
        for maybe_nan in [false, true] {
            with_guard(Facts::new(-1.0, 1.0, true, maybe_nan, false), |guard| {
                assert_eq!(admits(guard, f64::NAN), maybe_nan);
                for input in [-1.0, 0.0, 1.0] {
                    assert!(admits(guard, input), "rejected {input:?}");
                }
                for input in [f64::NEG_INFINITY, -2.0, -0.0, 0.5, 2.0, f64::INFINITY] {
                    assert!(!admits(guard, input), "admitted {input:?}");
                }
            });
        }
    }

    #[test]
    fn unbounded_uniform_guard_emits_no_interval_comparison() {
        with_guard(
            Facts::new(f64::NEG_INFINITY, f64::INFINITY, false, false, true),
            |guard| {
                assert!(!guard.values.iter().any(|value| matches!(
                    value.kind,
                    OpKind::Binary {
                        op: BinOp::Ge | BinOp::Le,
                        ..
                    }
                )));
                assert!(!admits(guard, f64::NAN));
                for input in [f64::NEG_INFINITY, -1.0, -0.0, 0.0, 0.5, 1.0, f64::INFINITY] {
                    assert!(admits(guard, input), "rejected {input:?}");
                }
            },
        );
    }
}
