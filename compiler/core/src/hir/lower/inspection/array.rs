use super::{
    Absent, BinOp, Diagnostic, Frame, FuncBuilder, HirType, OpKind, TypeId, ValueId, tags,
};

#[derive(Clone, Copy)]
struct Scan {
    index: ValueId,
    holes: ValueId,
    count: ValueId,
    numeric: ValueId,
}

impl Scan {
    fn args(self) -> Vec<ValueId> {
        vec![self.index, self.holes, self.count, self.numeric]
    }
}

impl FuncBuilder<'_> {
    pub(super) fn inspect_array(
        &mut self,
        frame: Frame,
        array: ValueId,
        element: &HirType,
        source: Option<TypeId>,
    ) -> Result<ValueId, Diagnostic> {
        let site = frame.site;
        let origin = self.origin(site);
        let length = self.push(OpKind::Length(array), HirType::NUMBER, origin.clone());
        let zero = self.inspect_number(0.0, site);
        let empty = self.inspect_bin(site, BinOp::Eq, length, zero, HirType::Bool);
        let empty = if frame.hidden {
            self.inspect_bool(false, site)
        } else {
            empty
        };
        let identity = self.inspect_enter(frame, array, empty, super::Format::Array)?;
        let output = self.inspect_output(site);
        let children = self.inspect_deeper(frame);
        let scan =
            self.inspect_array_entries(children, (array, length), (element, source), output)?;
        let has_remaining = self.inspect_array_tail(site, output, length, scan)?;
        if frame.hidden {
            return self.inspect_call(
                site,
                "inspectHiddenArrayLeave",
                vec![
                    frame.state,
                    identity,
                    frame.depth,
                    output,
                    scan.numeric,
                    has_remaining,
                    length,
                ],
            );
        }
        let yes = self.inspect_bool(true, site);
        self.inspect_call(
            site,
            "inspectLeave",
            vec![
                frame.state,
                identity,
                frame.depth,
                output,
                yes,
                scan.numeric,
                has_remaining,
            ],
        )
    }

    /// A sparse run occupies one position in the display limit, regardless of
    /// the number of array indices in it.
    fn inspect_array_entries(
        &mut self,
        children: Frame,
        (array, length): (ValueId, ValueId),
        (element, source): (&HirType, Option<TypeId>),
        output: ValueId,
    ) -> Result<Scan, Diagnostic> {
        let site = children.site;
        let origin = self.origin(site);
        let zero = self.inspect_number(0.0, site);
        let one = self.inspect_number(1.0, site);
        let maximum = self.inspect_call(site, "inspectArrayLimit", vec![])?;
        let (head, in_range, end) = (self.new_block(), self.new_block(), self.new_block());
        let scan = Scan {
            index: self.push_block_param(head, HirType::NUMBER, origin.clone()),
            holes: self.push_block_param(head, HirType::NUMBER, origin.clone()),
            count: self.push_block_param(head, HirType::NUMBER, origin.clone()),
            numeric: self.push_block_param(head, HirType::Bool, origin.clone()),
        };
        let yes = self.inspect_bool(true, site);
        let no = self.inspect_bool(false, site);
        self.inspect_jump(head, vec![zero, zero, zero, yes]);
        self.switch_to(head);
        let has_index = self.inspect_bin(site, BinOp::Lt, scan.index, length, HirType::Bool);
        let has_room = self.inspect_bin(site, BinOp::Lt, scan.count, maximum, HirType::Bool);
        let has_next = self.inspect_bin(site, BinOp::BitAnd, has_index, has_room, HirType::Bool);
        self.inspect_branch(has_next, in_range, end);
        self.switch_to(in_range);

        let read = self.walked_element(array, scan.index, element, &origin);
        let hole = self.inspect_array_hole(site, (array, scan.index), (read, element), &origin);
        let (skip, present) = (self.new_block(), self.new_block());
        self.inspect_branch(hole, skip, present);
        self.switch_to(skip);
        let index = self.inspect_bin(site, BinOp::Add, scan.index, one, HirType::NUMBER);
        let holes = self.inspect_bin(site, BinOp::Add, scan.holes, one, HirType::NUMBER);
        self.inspect_jump(
            head,
            Scan {
                index,
                holes,
                numeric: no,
                ..scan
            }
            .args(),
        );

        self.switch_to(present);
        let after_holes = self.inspect_bin(site, BinOp::Ne, scan.holes, zero, HirType::Bool);
        let (gap, element_block) = (self.new_block(), self.new_block());
        self.inspect_branch(after_holes, gap, element_block);
        self.switch_to(gap);
        self.inspect_array_note(site, "inspectHole", output, scan.holes)?;
        let count = self.inspect_bin(site, BinOp::Add, scan.count, one, HirType::NUMBER);
        self.inspect_jump(
            head,
            Scan {
                holes: zero,
                count,
                ..scan
            }
            .args(),
        );

        self.switch_to(element_block);
        let absent = source.map_or(Absent::Impossible, |ty| {
            self.absence_of_type(ty, element, false)
        });
        let rendered = self.inspect_child(children, read, source, absent)?;
        self.inspect_append(site, output, rendered);
        let numeric = self.inspect_array_numeric(site, read, scan.numeric);
        let index = self.inspect_bin(site, BinOp::Add, scan.index, one, HirType::NUMBER);
        let count = self.inspect_bin(site, BinOp::Add, scan.count, one, HirType::NUMBER);
        self.inspect_jump(
            head,
            Scan {
                index,
                count,
                numeric,
                ..scan
            }
            .args(),
        );

        self.switch_to(end);
        Ok(scan)
    }

    fn inspect_array_tail(
        &mut self,
        site: super::NodeId,
        output: ValueId,
        length: ValueId,
        scan: Scan,
    ) -> Result<ValueId, Diagnostic> {
        let zero = self.inspect_number(0.0, site);
        let remaining = self.inspect_bin(site, BinOp::Sub, length, scan.index, HirType::NUMBER);
        let has_remaining = self.inspect_bin(site, BinOp::Gt, remaining, zero, HirType::Bool);
        let (trailer, tail_holes, finish) = (self.new_block(), self.new_block(), self.new_block());
        self.inspect_branch(has_remaining, trailer, tail_holes);
        self.switch_to(trailer);
        self.inspect_array_note(site, "inspectRemaining", output, remaining)?;
        self.inspect_jump(finish, vec![]);
        self.switch_to(tail_holes);
        let trailing = self.inspect_bin(site, BinOp::Gt, scan.holes, zero, HirType::Bool);
        let add_holes = self.new_block();
        self.inspect_branch(trailing, add_holes, finish);
        self.switch_to(add_holes);
        self.inspect_array_note(site, "inspectHole", output, scan.holes)?;
        self.inspect_jump(finish, vec![]);
        self.switch_to(finish);
        Ok(has_remaining)
    }

    fn inspect_array_hole(
        &mut self,
        site: super::NodeId,
        (array, index): (ValueId, ValueId),
        (read, element): (ValueId, &HirType),
        origin: &super::Origin,
    ) -> ValueId {
        if self.may_miss_values(array, element) {
            self.call_runtime(
                crate::hir::holes::values::AT,
                vec![array, index],
                HirType::Bool,
                origin,
            )
        } else if tags::payload_is_a_reference(element) && element.counting().is_none() {
            self.call_runtime(
                crate::hir::holes::HOLE_IS,
                vec![read],
                HirType::Bool,
                origin,
            )
        } else {
            self.inspect_bool(false, site)
        }
    }

    fn inspect_array_note(
        &mut self,
        site: super::NodeId,
        name: &str,
        output: ValueId,
        count: ValueId,
    ) -> Result<(), Diagnostic> {
        let text = self.inspect_call(site, name, vec![count])?;
        self.inspect_append(site, output, text);
        Ok(())
    }

    fn inspect_array_numeric(
        &mut self,
        site: super::NodeId,
        read: ValueId,
        so_far: ValueId,
    ) -> ValueId {
        match self.values[read.0 as usize].ty {
            HirType::Float { .. } | HirType::Int { .. } | HirType::BigInt => so_far,
            HirType::Erased => {
                let origin = self.origin(site);
                let ty = HirType::Int {
                    bits: 32,
                    signed: false,
                };
                let tag = self.push(OpKind::TagOf { value: read }, ty.clone(), origin.clone());
                let number = self.push(
                    OpKind::ConstInt(i128::from(tags::NUMBER)),
                    ty.clone(),
                    origin.clone(),
                );
                let bigint = self.push(OpKind::ConstInt(i128::from(tags::BIGINT)), ty, origin);
                let number = self.inspect_bin(site, BinOp::Eq, tag, number, HirType::Bool);
                let bigint = self.inspect_bin(site, BinOp::Eq, tag, bigint, HirType::Bool);
                let numeric = self.inspect_bin(site, BinOp::BitOr, number, bigint, HirType::Bool);
                self.inspect_bin(site, BinOp::BitAnd, so_far, numeric, HirType::Bool)
            }
            _ => self.inspect_bool(false, site),
        }
    }
}
