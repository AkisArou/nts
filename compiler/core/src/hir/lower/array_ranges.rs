//! The array methods over part of an array: a search from an index, and a
//! `fill` between two.
//!
//! Each is one counted loop whatever the slots hold, since an element read, a
//! store and `===` are the same operations at every kind. The whole-array
//! forms stay runtime helpers, which a whole search or fill is fastest as.

use super::{
    BinOp, BlockId, Diagnostic, FuncBuilder, HirType, ManagedType, MethodsOf, NodeId,
    NumericBuiltin, OpKind, Origin, Place, Terminator, UnOp, ValueId,
};
use crate::hir::array_helpers::ArrayOp;

impl FuncBuilder<'_> {
    /// `xs.indexOf(value, from)`, `lastIndexOf` and `includes`.
    pub(super) fn lower_search_from(
        &mut self,
        id: NodeId,
        op: ArrayOp,
        (receiver, element): (ValueId, &HirType),
        (name, arguments): (&str, &[NodeId]),
    ) -> Result<ValueId, Diagnostic> {
        let [value, _] = arguments else {
            return Err(self.unsupported(id, "an array search with this many arguments"));
        };
        let includes = op == ArrayOp::Includes;
        if includes && *element == HirType::Erased {
            return Err(self.unsupported(
                id,
                "`includes` from an index over erased elements, which finds a NaN",
            ));
        }
        let mut args = vec![receiver];
        self.lower_method_arguments(id, (MethodsOf::Array, name), arguments, &mut args)?;
        if *element != HirType::Erased && self.values[args[1].0 as usize].ty == HirType::Erased {
            return Err(self.unsupported(
                *value,
                "a search from an index for a value of another representation",
            ));
        }
        let needle = self.coerce(args[1], element, *value)?;
        let from = self.coerce(args[2], &HirType::NUMBER, id)?;
        Ok(self.search_range(id, op, (receiver, element), (needle, Some(from))))
    }

    /// `view.indexOf(value, from)`, `lastIndexOf` and `includes`, whose
    /// elements and value are compared as numbers.
    pub(super) fn lower_view_search(
        &mut self,
        id: NodeId,
        op: ArrayOp,
        view: ValueId,
        (name, arguments): (&str, &[NodeId]),
    ) -> Result<ValueId, Diagnostic> {
        let (value, from) = match arguments {
            [value] => (value, None),
            [value, from] => (value, Some(from)),
            _ => {
                return Err(self.unsupported(id, &format!("a `{name}` with this many arguments")));
            }
        };
        let needle = self.lower_expression(*value)?;
        let kind = self.view_kind(view).expect("a typed array receiver");
        let needle = self.coerce(needle, kind.content_type(), *value)?;
        let from = match from {
            Some(node) => {
                let from = self.lower_expression(*node)?;
                Some(self.coerce(from, &HirType::NUMBER, *node)?)
            }
            None => None,
        };
        self.validate_view(id, view, name)?;
        Ok(self.search_range(id, op, (view, kind.content_type()), (needle, from)))
    }

    /// The search's loop, from `from` or from the end it starts at.
    fn search_range(
        &mut self,
        id: NodeId,
        op: ArrayOp,
        (receiver, element): (ValueId, &HirType),
        (needle, from): (ValueId, Option<ValueId>),
    ) -> ValueId {
        let includes = op == ArrayOp::Includes;
        let origin = self.origin(id);
        let length = self.push(OpKind::Length(receiver), HirType::NUMBER, origin.clone());
        let backwards = op == ArrayOp::LastIndexOf;
        let (start, bound, step) = if backwards {
            let one = self.range_number(1.0, &origin);
            let last = self.range_arithmetic(BinOp::Sub, length, one, &origin);
            let start = match from {
                Some(from) => {
                    let start = self.relative_index(from, length, -1.0, &origin);
                    self.range_arithmetic(BinOp::Min, start, last, &origin)
                }
                None => last,
            };
            (start, self.range_number(0.0, &origin), -1.0)
        } else {
            let start = match from {
                Some(from) => self.relative_index(from, length, 0.0, &origin),
                None => self.range_number(0.0, &origin),
            };
            (start, length, 1.0)
        };

        let answer = if includes {
            HirType::Bool
        } else {
            HirType::NUMBER
        };
        let absent = if includes {
            self.push(OpKind::ConstBool(false), HirType::Bool, origin.clone())
        } else {
            self.range_number(-1.0, &origin)
        };
        let (next, done) = (self.new_block(), self.new_block());
        let result = self.push_block_param(done, answer, origin.clone());
        let (header, at) = self.enter_range(
            start,
            (if backwards { BinOp::Ge } else { BinOp::Lt }, bound),
            (done, vec![absent]),
            &origin,
        );
        if self.may_miss_values(receiver, element) {
            // `indexOf` does not visit a hole.
            let hole = self.runtime_call(
                crate::hir::holes::values::AT,
                vec![receiver, at],
                HirType::Bool,
                origin.clone(),
            );
            let present = self.new_block();
            self.range_branch(hole, (next, Vec::new()), (present, Vec::new()));
            self.switch_to(present);
        }
        let read = self.walked_element(receiver, at, element, &origin);
        let found = self.search_matches(
            read,
            needle,
            includes && *element != HirType::BigInt,
            &origin,
        );
        let answer = if includes { found } else { at };
        self.range_branch(found, (done, vec![answer]), (next, Vec::new()));
        self.leave_range(next, (header, at), step, &origin);
        self.switch_to(done);
        result
    }

    /// `===`, and for `includes` over numbers `SameValueZero`, which also finds
    /// one NaN by another.
    fn search_matches(
        &mut self,
        element: ValueId,
        needle: ValueId,
        includes: bool,
        origin: &Origin,
    ) -> ValueId {
        let mut compare = |op, lhs, rhs| self.range_test(op, lhs, rhs, origin);
        let equal = compare(BinOp::Eq, element, needle);
        if !includes {
            return equal;
        }
        let (held, wanted) = (
            compare(BinOp::Ne, element, element),
            compare(BinOp::Ne, needle, needle),
        );
        let both = compare(BinOp::BitAnd, held, wanted);
        compare(BinOp::BitOr, equal, both)
    }

    /// `xs.fill(value, start, end)`, answering `xs`.
    pub(super) fn lower_fill_range(
        &mut self,
        id: NodeId,
        receiver: ValueId,
        element: &HirType,
        arguments: &[NodeId],
    ) -> Result<ValueId, Diagnostic> {
        let ([value, range @ ..], 2 | 3) = (arguments, arguments.len()) else {
            return Err(self.unsupported(id, "a `fill` with this many arguments"));
        };
        let method = NumericBuiltin::Method(MethodsOf::Array, "fill");
        let stored = self.lower_expecting(*value, element)?;
        let stored = self.coerce(stored, element, *value)?;
        let raw = range
            .iter()
            .map(|node| self.builtin_raw_argument(*node, true))
            .collect::<Result<Vec<_>, _>>()?;
        let origin = self.origin(id);
        let length = self.push(OpKind::Length(receiver), HirType::NUMBER, origin.clone());
        let mut bounds = [self.range_number(0.0, &origin), length];
        for (at, (node, value)) in range.iter().zip(raw).enumerate() {
            let number = self.builtin_number_argument((id, *node), method, at + 2, value)?;
            let number = self.coerce(number, &HirType::NUMBER, *node)?;
            bounds[at] = self.relative_index(number, length, 0.0, &origin);
        }
        let [start, end] = bounds;
        let end = self.range_arithmetic(BinOp::Min, end, length, &origin);
        let (next, done) = (self.new_block(), self.new_block());
        let (header, at) = self.enter_range(start, (BinOp::Lt, end), (done, Vec::new()), &origin);
        self.push(
            OpKind::ArraySet {
                array: receiver,
                index: at,
                value: stored,
                checked: true,
            },
            HirType::Void,
            origin.clone(),
        );
        self.terminate(Terminator::Jump {
            target: next,
            args: Vec::new(),
        });
        self.leave_range(next, (header, at), 1.0, &origin);
        self.switch_to(done);
        let ty = HirType::Managed(ManagedType::Array(Box::new(element.clone())));
        debug_assert_eq!(self.values[receiver.0 as usize].ty, ty);
        Ok(receiver)
    }

    /// The loop's header and body: `at` from `start` while `at op bound`, and
    /// `exit` where it is not. Leaves the builder in the body.
    pub(super) fn enter_range(
        &mut self,
        start: ValueId,
        (op, bound): (BinOp, ValueId),
        exit: (BlockId, Vec<ValueId>),
        origin: &Origin,
    ) -> (BlockId, ValueId) {
        let (header, body) = (self.new_block(), self.new_block());
        let at = self.push_block_param(header, HirType::NUMBER, origin.clone());
        self.terminate(Terminator::Jump {
            target: header,
            args: vec![start],
        });
        self.switch_to(header);
        let more = self.range_test(op, at, bound, origin);
        self.range_branch(more, (body, Vec::new()), exit);
        self.switch_to(body);
        (header, at)
    }

    /// The loop's latch: `at` moved by `step`, back to the header.
    pub(super) fn leave_range(
        &mut self,
        next: BlockId,
        (header, at): (BlockId, ValueId),
        step: f64,
        origin: &Origin,
    ) {
        self.switch_to(next);
        let step = self.range_number(step, origin);
        let moved = self.range_arithmetic(BinOp::Add, at, step, origin);
        self.terminate(Terminator::Jump {
            target: header,
            args: vec![moved],
        });
    }

    /// An index as the specification reads one: an integer, NaN being 0.
    pub(super) fn whole_index(&mut self, index: ValueId, origin: &Origin) -> ValueId {
        let whole = self.push(
            OpKind::Unary {
                op: UnOp::Trunc,
                operand: index,
            },
            HirType::NUMBER,
            origin.clone(),
        );
        let zero = self.range_number(0.0, origin);
        // Truncating -0.5 is -0, and the index a search answers is 0.
        let whole = self.range_arithmetic(BinOp::Add, whole, zero, origin);
        let nan = self.range_test(BinOp::Ne, whole, whole, origin);
        let settled = self.new_block();
        let answer = self.push_block_param(settled, HirType::NUMBER, origin.clone());
        let number = self.new_block();
        self.range_branch(nan, (settled, vec![zero]), (number, Vec::new()));
        self.switch_to(number);
        self.terminate(Terminator::Jump {
            target: settled,
            args: vec![whole],
        });
        self.switch_to(settled);
        answer
    }

    /// A relative index: a negative one counts from `length` and is no less
    /// than `floor`.
    fn relative_index(
        &mut self,
        index: ValueId,
        length: ValueId,
        floor: f64,
        origin: &Origin,
    ) -> ValueId {
        let whole = self.whole_index(index, origin);
        let zero = self.range_number(0.0, origin);
        let below = self.range_test(BinOp::Lt, whole, zero, origin);
        let (negative, settled) = (self.new_block(), self.new_block());
        let answer = self.push_block_param(settled, HirType::NUMBER, origin.clone());
        self.range_branch(below, (negative, Vec::new()), (settled, vec![whole]));
        self.switch_to(negative);
        let from_end = self.range_arithmetic(BinOp::Add, length, whole, origin);
        let floor = self.range_number(floor, origin);
        let clamped = self.range_arithmetic(BinOp::Max, from_end, floor, origin);
        self.terminate(Terminator::Jump {
            target: settled,
            args: vec![clamped],
        });
        self.switch_to(settled);
        answer
    }

    /// `view.set(array, offset)`: each element converted as `view[i] = v`
    /// converts one. A run the view has no room for throws before any is
    /// written.
    pub(super) fn lower_view_set_from_array(
        &mut self,
        id: NodeId,
        view: ValueId,
        source: ValueId,
        offset: Option<ValueId>,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(id);
        let count = self.push(OpKind::Length(source), HirType::NUMBER, origin.clone());
        let start = self.view_set_start(id, view, count, offset)?;
        self.copy_into_view(id, source, count, (view, start))?;
        Ok(self.push(OpKind::ConstFloat(0.0), HirType::Void, origin))
    }

    /// Where a `set` of `count` elements starts, which is nowhere but the
    /// view's own first element where no offset is given. Throws where the
    /// run does not fit.
    pub(super) fn view_set_start(
        &mut self,
        id: NodeId,
        view: ValueId,
        count: ValueId,
        offset: Option<ValueId>,
    ) -> Result<Option<ValueId>, Diagnostic> {
        let origin = self.origin(id);
        let zero = self.range_number(0.0, &origin);
        let room = self.runtime_call(
            "nts_view_length",
            vec![view],
            HirType::NUMBER,
            origin.clone(),
        );
        let (start, end) = match offset {
            Some(offset) => {
                let start = self.whole_index(offset, &origin);
                let end = self.range_arithmetic(BinOp::Add, start, count, &origin);
                (start, end)
            }
            None => (zero, count),
        };
        let outside = [
            self.range_test(BinOp::Lt, start, zero, &origin),
            self.range_test(BinOp::Gt, end, room, &origin),
        ];
        for refused in outside {
            self.refuse_when(id, refused, "RangeError", "offset is out of bounds")?;
        }
        Ok(offset.map(|_| start))
    }

    /// Every element of the array `source`, in order, stored into `view` from
    /// `start`, or from its first. Leaves the builder after the loop.
    pub(super) fn copy_into_view(
        &mut self,
        id: NodeId,
        source: ValueId,
        count: ValueId,
        (view, start): (ValueId, Option<ValueId>),
    ) -> Result<(), Diagnostic> {
        let element = match &self.values[source.0 as usize].ty {
            HirType::Managed(ManagedType::Array(element)) => (**element).clone(),
            _ => {
                return Err(
                    self.unsupported(id, "a typed array copied from something with no elements")
                );
            }
        };
        let origin = self.origin(id);
        let first = self.range_number(0.0, &origin);
        let done = self.new_block();
        let (header, at) = self.enter_range(first, (BinOp::Lt, count), (done, Vec::new()), &origin);
        // Checked, because `bounds.rs` is where an index proof is spent or kept.
        let value = self.push(
            OpKind::ArrayGet {
                array: source,
                index: at,
                checked: true,
            },
            element,
            origin.clone(),
        );
        let index = match start {
            Some(start) => self.range_arithmetic(BinOp::Add, start, at, &origin),
            None => at,
        };
        self.write_place(id, &Place::Element { array: view, index }, value)?;
        let next = self.new_block();
        self.terminate(Terminator::Jump {
            target: next,
            args: Vec::new(),
        });
        self.leave_range(next, (header, at), 1.0, &origin);
        self.switch_to(done);
        Ok(())
    }

    pub(super) fn range_test(
        &mut self,
        op: BinOp,
        lhs: ValueId,
        rhs: ValueId,
        origin: &Origin,
    ) -> ValueId {
        self.push(
            OpKind::Binary { op, lhs, rhs },
            HirType::Bool,
            origin.clone(),
        )
    }

    pub(super) fn range_branch(
        &mut self,
        cond: ValueId,
        (then_target, then_args): (BlockId, Vec<ValueId>),
        (else_target, else_args): (BlockId, Vec<ValueId>),
    ) {
        self.terminate(Terminator::Branch {
            cond,
            then_target,
            then_args,
            else_target,
            else_args,
        });
    }

    pub(super) fn range_number(&mut self, value: f64, origin: &Origin) -> ValueId {
        self.push(OpKind::ConstFloat(value), HirType::NUMBER, origin.clone())
    }

    pub(super) fn range_arithmetic(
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
}
