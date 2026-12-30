//! The typed-array methods that read or move elements one at a time: the
//! searches, `at`, the callbacks' walks, and the four that answer their
//! elements in another order.
//!
//! A typed array holds every element at its own width, and JavaScript sees each
//! as a number, so a read here converts to one and a store converts back as
//! `view[i] = v` does. The walks are the arrays' own loops
//! ([`FuncBuilder::lower_iteration`]); what is here is what differs. A
//! `BigInt64Array`'s elements are not numbers, and its methods stay refused.

use super::iteration_callbacks::{Iteration, IterationCallback, iteration_method};
use super::{
    Absent, ArrayFill, BinOp, ClassTest, Diagnostic, FuncBuilder, HirType, ManagedType, NodeId,
    OpKind, Origin, Place, PropertyKey, Terminator, UnOp, ValueId, syntax,
};
use crate::hir::array_helpers::ArrayOp;

pub(super) fn element_method(name: &str) -> bool {
    iteration_method(name).is_some()
        || matches!(
            name,
            "at" | "with"
                | "reverse"
                | "toReversed"
                | "sort"
                | "toSorted"
                | "indexOf"
                | "lastIndexOf"
                | "includes"
        )
}

pub(super) fn has_written_species(probe: &FuncBuilder<'_>, class: NodeId) -> bool {
    probe.children(class).into_iter().any(|member| {
        probe.kind_of(member) == Some(syntax::CONSTRUCTOR)
            || (super::is_static_member(probe.snapshot, member)
                && probe.member_key(member).is_some_and(|key| {
                    probe
                        .snapshot
                        .key_is_well_known(&key, nts_semantic_schema::WellKnownSymbol::Species)
                }))
    })
}

impl FuncBuilder<'_> {
    pub(super) fn view_method_can_raise(&self, id: NodeId) -> bool {
        let Some(member) = self.call_site(id).and_then(|site| site.method_member(self)) else {
            return false;
        };
        let Some(PropertyKey::Name(name)) = self.access_key(member.access, "") else {
            return false;
        };
        element_method(&name)
            && matches!(
                self.type_of(member.receiver),
                Some(HirType::Managed(ManagedType::View(_)))
            )
            && self
                .view_member_owner(member.receiver, member.key)
                .is_none()
    }

    pub(super) fn validate_view(
        &mut self,
        id: NodeId,
        view: ValueId,
        method: &str,
    ) -> Result<(), Diagnostic> {
        let (method, invalidity) = match method {
            "reduce" => ("reduce", "a detached ArrayBuffer"),
            "findLastIndex" => ("findIndexLast", "a detached or out-of-bounds ArrayBuffer"),
            _ => (method, "a detached or out-of-bounds ArrayBuffer"),
        };
        self.require_live_view(
            id,
            view,
            &format!("Cannot perform %TypedArray%.prototype.{method} on {invalidity}"),
        )
    }

    pub(super) fn require_live_view(
        &mut self,
        id: NodeId,
        view: ValueId,
        message: &str,
    ) -> Result<(), Diagnostic> {
        let origin = self.origin(id);
        let invalid = self.call_runtime(
            crate::hir::views::OUT_OF_BOUNDS,
            vec![view],
            HirType::Bool,
            &origin,
        );
        self.refuse_when(id, invalid, "TypeError", message)
    }

    /// The element a typed array holds, where its elements are numbers.
    pub(super) fn view_element(&self, value: ValueId) -> Option<HirType> {
        super::typed_arrays::numeric_view_element(&self.values[value.0 as usize].ty).cloned()
    }

    /// `name` on the typed array `receiver`; `None` for a method that is not
    /// one of these.
    pub(super) fn lower_view_elements(
        &mut self,
        id: NodeId,
        receiver: ValueId,
        name: &str,
        arguments: &[NodeId],
    ) -> Result<Option<ValueId>, Diagnostic> {
        let Some(element) = self.view_element(receiver) else {
            return Ok(None);
        };
        if let Some(walked) = iteration_method(name) {
            let (callback, seed) = self.iteration_arguments(id, name, walked, arguments)?;
            self.require_written_callback(id, name, callback)?;
            let seed = match seed {
                Some(node) => Some(self.lower_seed(id, node)?),
                None => None,
            };
            self.validate_view(id, receiver, name)?;
            return self
                .lower_iteration(
                    id,
                    receiver,
                    &element,
                    IterationCallback::Written(callback),
                    walked,
                    seed,
                )
                .map(Some);
        }
        let answer = match name {
            "indexOf" => self.lower_view_search(id, ArrayOp::IndexOf, receiver, (name, arguments)),
            "lastIndexOf" => {
                self.lower_view_search(id, ArrayOp::LastIndexOf, receiver, (name, arguments))
            }
            "includes" => {
                self.lower_view_search(id, ArrayOp::Includes, receiver, (name, arguments))
            }
            "at" => self.lower_view_at(id, receiver, arguments),
            "with" => self.lower_view_with(id, receiver, &element, arguments),
            "reverse" => self.lower_view_reverse(id, receiver, arguments),
            "toReversed" => self.lower_view_to_reversed(id, receiver, &element, arguments),
            "sort" | "toSorted" => self.lower_view_sort(id, receiver, &element, (name, arguments)),
            _ => return Ok(None),
        };
        answer.map(Some)
    }

    /// `view[at]` as the number it is.
    pub(super) fn view_read(&mut self, view: ValueId, at: ValueId, origin: &Origin) -> ValueId {
        let read = self.view_slot(view, at, origin);
        self.element_as_number(read, origin)
    }

    fn view_slot(&mut self, view: ValueId, at: ValueId, origin: &Origin) -> ValueId {
        let element = match &self.values[view.0 as usize].ty {
            HirType::Managed(ManagedType::View(element)) => (**element).clone(),
            other => unreachable!("a typed array's element read of {other:?}"),
        };
        self.push(
            OpKind::ArrayGet {
                array: view,
                index: at,
                checked: true,
            },
            element,
            origin.clone(),
        )
    }

    /// An element read at its own width, as the number JavaScript sees.
    pub(super) fn element_as_number(&mut self, read: ValueId, origin: &Origin) -> ValueId {
        if self.values[read.0 as usize].ty == HirType::NUMBER {
            return read;
        }
        self.push(OpKind::Convert(read), HirType::NUMBER, origin.clone())
    }

    /// `view[at]`, or `undefined` for an invalid integer index.
    pub(super) fn view_read_or_undefined(
        &mut self,
        view: ValueId,
        at: ValueId,
        whole: bool,
        origin: &Origin,
    ) -> ValueId {
        let zero = self.range_number(0.0, origin);
        let length = self.push(OpKind::Length(view), HirType::NUMBER, origin.clone());
        let (above, present, done) = (self.new_block(), self.new_block(), self.new_block());
        let answer = self.push_block_param(done, HirType::Erased, origin.clone());
        let undefined = self.push(OpKind::ConstUndefined, HirType::Erased, origin.clone());
        let begins = self.range_test(BinOp::Ge, at, zero, origin);
        self.range_branch(begins, (above, Vec::new()), (done, vec![undefined]));
        self.switch_to(above);
        let ends = self.range_test(BinOp::Lt, at, length, origin);
        self.range_branch(ends, (present, Vec::new()), (done, vec![undefined]));
        self.switch_to(present);
        if !whole {
            let read = self.new_block();
            let truncated = self.push(
                OpKind::Unary {
                    op: UnOp::Trunc,
                    operand: at,
                },
                HirType::NUMBER,
                origin.clone(),
            );
            let integral = self.range_test(BinOp::Eq, at, truncated, origin);
            self.range_branch(integral, (read, Vec::new()), (done, vec![undefined]));
            self.switch_to(read);
        }
        let value = self.view_read(view, at, origin);
        let value = self.erase_number(value, origin);
        self.terminate(Terminator::Jump {
            target: done,
            args: vec![value],
        });
        self.switch_to(done);
        answer
    }

    pub(super) fn erase_number(&mut self, value: ValueId, origin: &Origin) -> ValueId {
        self.push(
            OpKind::Erase {
                value,
                absent: Absent::Impossible,
                slots: Absent::Impossible,
            },
            HirType::Erased,
            origin.clone(),
        )
    }

    /// The answer a typed array's walk carries where an array's carries
    /// another: `find` the element itself, `undefined` until one is found, and
    /// `filter` how many it has kept.
    pub(super) fn view_walk_answer(&mut self, kind: Iteration, origin: &Origin) -> Option<u32> {
        let start = match kind {
            Iteration::Find => self.push(OpKind::ConstUndefined, HirType::Erased, origin.clone()),
            Iteration::Filter => self.range_number(0.0, origin),
            _ => return None,
        };
        let symbol = self.synthetic_symbol();
        self.bindings.insert(symbol, start);
        Some(symbol)
    }

    /// Write `element` at `count` and count it, or do neither.
    pub(super) fn keep_in_view(
        &mut self,
        id: NodeId,
        (view, count): (ValueId, u32),
        element: ValueId,
        cond: ValueId,
    ) -> Result<(), Diagnostic> {
        let origin = self.origin(id);
        let kept = self.bindings[&count];
        let (keeping, rest) = (self.new_block(), self.new_block());
        let counted = self.push_block_param(rest, HirType::NUMBER, origin.clone());
        self.range_branch(cond, (keeping, Vec::new()), (rest, vec![kept]));
        self.switch_to(keeping);
        self.write_place(
            id,
            &Place::Element {
                array: view,
                index: kept,
            },
            element,
        )?;
        let one = self.range_number(1.0, &origin);
        let more = self.range_arithmetic(BinOp::Add, kept, one, &origin);
        self.terminate(Terminator::Jump {
            target: rest,
            args: vec![more],
        });
        self.switch_to(rest);
        self.bindings.insert(count, counted);
        Ok(())
    }

    /// The first `count` elements of `view`, in a buffer of their own.
    pub(super) fn view_first(
        &mut self,
        id: NodeId,
        view: ValueId,
        count: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(id);
        let ty = self.values[view.0 as usize].ty.clone();
        let zero = self.range_number(0.0, &origin);
        let made = self.call_runtime("nts_view_slice", vec![view, zero, count], ty, &origin);
        self.guard_allocated_view(id, made)?;
        Ok(made)
    }

    fn view_index_argument(
        &mut self,
        id: NodeId,
        argument: Option<&NodeId>,
    ) -> Result<ValueId, Diagnostic> {
        let zero = {
            let origin = self.origin(id);
            self.range_number(0.0, &origin)
        };
        self.view_number(id, argument, zero)
    }

    /// `at` and `with` count a negative index from the end.
    fn view_position(&mut self, id: NodeId, view: ValueId, index: ValueId) -> ValueId {
        let origin = self.origin(id);
        let index = self.whole_index(index, &origin);
        let length = self.push(OpKind::Length(view), HirType::NUMBER, origin.clone());
        let zero = self.range_number(0.0, &origin);
        let (behind, settled) = (self.new_block(), self.new_block());
        let position = self.push_block_param(settled, HirType::NUMBER, origin.clone());
        let negative = self.range_test(BinOp::Lt, index, zero, &origin);
        self.range_branch(negative, (behind, Vec::new()), (settled, vec![index]));
        self.switch_to(behind);
        let from_the_end = self.range_arithmetic(BinOp::Add, length, index, &origin);
        self.terminate(Terminator::Jump {
            target: settled,
            args: vec![from_the_end],
        });
        self.switch_to(settled);
        position
    }

    fn lower_view_at(
        &mut self,
        id: NodeId,
        view: ValueId,
        arguments: &[NodeId],
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(id);
        let index = self.view_index_argument(id, arguments.first())?;
        self.validate_view(id, view, "at")?;
        let at = self.view_position(id, view, index);
        Ok(self.view_read_or_undefined(view, at, true, &origin))
    }

    /// `view.with(index, value)`: a copy with one element replaced. The value
    /// converts before the index is tested, as the specification orders them.
    fn lower_view_with(
        &mut self,
        id: NodeId,
        view: ValueId,
        element: &HirType,
        arguments: &[NodeId],
    ) -> Result<ValueId, Diagnostic> {
        let [index, value] = arguments else {
            return Err(self.unsupported(id, "a `with` without an index and a value"));
        };
        let origin = self.origin(id);
        let index = self.view_index_argument(id, Some(index))?;
        let value = self.lower_expression(*value)?;
        let value = self.coerce(value, &HirType::NUMBER, id)?;
        self.validate_view(id, view, "with")?;
        let at = self.view_position(id, view, index);
        let length = self.push(OpKind::Length(view), HirType::NUMBER, origin.clone());
        let zero = self.range_number(0.0, &origin);
        for outside in [
            self.range_test(BinOp::Lt, at, zero, &origin),
            self.range_test(BinOp::Ge, at, length, &origin),
        ] {
            self.refuse_when(id, outside, "RangeError", "Invalid typed array index")?;
        }
        let copy = self.fresh_view(id, element, length)?;
        self.copy_view(copy, view, zero, &origin);
        self.write_place(
            id,
            &Place::Element {
                array: copy,
                index: at,
            },
            value,
        )?;
        Ok(copy)
    }

    /// `view.reverse()`, in place: a swap of each pair about the middle.
    fn lower_view_reverse(
        &mut self,
        id: NodeId,
        view: ValueId,
        arguments: &[NodeId],
    ) -> Result<ValueId, Diagnostic> {
        if !arguments.is_empty() {
            return Err(self.unsupported(id, "a `reverse` with arguments"));
        }
        self.validate_view(id, view, "reverse")?;
        let origin = self.origin(id);
        let length = self.push(OpKind::Length(view), HirType::NUMBER, origin.clone());
        let zero = self.range_number(0.0, &origin);
        let one = self.range_number(1.0, &origin);
        let last = self.range_arithmetic(BinOp::Sub, length, one, &origin);
        let half = self.range_number(0.5, &origin);
        let middle = self.range_arithmetic(BinOp::Mul, last, half, &origin);
        let done = self.new_block();
        let (header, at) = self.enter_range(zero, (BinOp::Lt, middle), (done, Vec::new()), &origin);
        let across = self.range_arithmetic(BinOp::Sub, last, at, &origin);
        // Move each slot at its own width. Widening a Float32 NaN to a
        // number and back can change its bits, observable through a byte view.
        let (low, high) = (
            self.view_slot(view, at, &origin),
            self.view_slot(view, across, &origin),
        );
        for (index, value) in [(at, high), (across, low)] {
            self.push(
                OpKind::ArraySet {
                    array: view,
                    index,
                    value,
                    checked: true,
                },
                HirType::Void,
                origin.clone(),
            );
        }
        let next = self.new_block();
        self.terminate(Terminator::Jump {
            target: next,
            args: Vec::new(),
        });
        self.leave_range(next, (header, at), 1.0, &origin);
        self.switch_to(done);
        Ok(view)
    }

    fn lower_view_to_reversed(
        &mut self,
        id: NodeId,
        view: ValueId,
        element: &HirType,
        arguments: &[NodeId],
    ) -> Result<ValueId, Diagnostic> {
        if !arguments.is_empty() {
            return Err(self.unsupported(id, "a `toReversed` with arguments"));
        }
        self.validate_view(id, view, "toReversed")?;
        let origin = self.origin(id);
        let length = self.push(OpKind::Length(view), HirType::NUMBER, origin.clone());
        let copy = self.fresh_view(id, element, length)?;
        let one = self.range_number(1.0, &origin);
        let last = self.range_arithmetic(BinOp::Sub, length, one, &origin);
        self.each_index(length, &origin, |lower, index| {
            let from = lower.range_arithmetic(BinOp::Sub, last, index, &origin);
            let value = lower.view_read(view, from, &origin);
            lower.write_place(id, &Place::Element { array: copy, index }, value)
        })?;
        Ok(copy)
    }

    /// `sort` and `toSorted`. With no comparator the order is the elements'
    /// own, which the runtime knows. With one, they are sorted as an array of
    /// numbers, the list the specification collects, and written back.
    fn lower_view_sort(
        &mut self,
        id: NodeId,
        view: ValueId,
        element: &HirType,
        (name, arguments): (&str, &[NodeId]),
    ) -> Result<ValueId, Diagnostic> {
        let member = self
            .children(id)
            .first()
            .and_then(|callee| self.children(*callee).last().copied())
            .ok_or_else(|| self.unsupported(id, &format!("a `{name}` with no receiver")))?;
        let origin = self.origin(id);
        self.validate_view(id, view, name)?;
        let length = self.push(OpKind::Length(view), HirType::NUMBER, origin.clone());
        if arguments.is_empty() {
            let target = if name == "toSorted" {
                let zero = self.range_number(0.0, &origin);
                let copy = self.fresh_view(id, element, length)?;
                self.copy_view(copy, view, zero, &origin);
                copy
            } else {
                view
            };
            self.call_runtime("nts_view_sort", vec![target], HirType::Void, &origin);
            return Ok(target);
        }
        let numbers = self.view_as_numbers(view, length, &origin);
        let ty = self.values[numbers.0 as usize].ty.clone();
        let sorted = self.lower_sort(id, (member, "sort"), (numbers, &ty, false), arguments)?;
        let (target, stored) = if name == "toSorted" {
            (self.fresh_view(id, element, length)?, length)
        } else {
            // A comparator can shrink or detach the buffer. Only the slots
            // still present take a write from the sorted snapshot.
            let current = self.push(OpKind::Length(view), HirType::NUMBER, origin.clone());
            (
                view,
                self.range_arithmetic(BinOp::Min, length, current, &origin),
            )
        };
        self.copy_into_view(id, sorted, stored, (target, None))?;
        Ok(target)
    }

    /// The elements of `view` in a new `number[]`.
    fn view_as_numbers(&mut self, view: ValueId, length: ValueId, origin: &Origin) -> ValueId {
        let numbers = self.push(
            OpKind::ArrayNew {
                length,
                fill: ArrayFill::Uninitialized,
                region: None,
            },
            HirType::Managed(ManagedType::Array(Box::new(HirType::NUMBER))),
            origin.clone(),
        );
        let zero = self.range_number(0.0, origin);
        let done = self.new_block();
        let (header, at) = self.enter_range(zero, (BinOp::Lt, length), (done, Vec::new()), origin);
        let value = self.view_read(view, at, origin);
        self.push(
            OpKind::ArraySet {
                array: numbers,
                index: at,
                value,
                checked: true,
            },
            HirType::Void,
            origin.clone(),
        );
        let next = self.new_block();
        self.terminate(Terminator::Jump {
            target: next,
            args: Vec::new(),
        });
        self.leave_range(next, (header, at), 1.0, origin);
        self.switch_to(done);
        numbers
    }

    /// A new typed array of `count` zeros and of `view`'s own class: what `map`
    /// and `filter` answer through the species.
    pub(super) fn view_like(
        &mut self,
        id: NodeId,
        view: ValueId,
        count: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(id);
        let ty = self.values[view.0 as usize].ty.clone();
        if let Some(classes) = self.hierarchy.view_species.get(&ty).cloned() {
            let value = self.erased_from(view, id, &origin);
            let custom_species = self.push(
                OpKind::InstanceOf {
                    value,
                    classes,
                    test: ClassTest::ViewSpecies,
                },
                HirType::Bool,
                origin.clone(),
            );
            self.stop_when(
                id,
                custom_species,
                "a typed array method that calls a custom species constructor",
            );
        }
        let made = self.call_runtime("nts_view_like", vec![view, count], ty, &origin);
        self.guard_allocated_view(id, made)?;
        Ok(made)
    }

    pub(super) fn copy_view(
        &mut self,
        to: ValueId,
        from: ValueId,
        start: ValueId,
        origin: &Origin,
    ) {
        self.call_runtime("nts_view_set", vec![to, from, start], HirType::Void, origin);
    }
}
