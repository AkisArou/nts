use super::{
    Absent, BinOp, Diagnostic, Format, Frame, FuncBuilder, HirType, ManagedType, NodeId, OpKind,
    TEXT, ValueId,
};
use crate::hir::{ClassTest, ViewClasses, builtin::ElementKind};

impl FuncBuilder<'_> {
    pub(super) fn inspect_view(
        &mut self,
        frame: Frame,
        view: ValueId,
        kind: ElementKind,
        classes: &ViewClasses,
    ) -> Result<ValueId, Diagnostic> {
        let site = frame.site;
        let length = self.view_property(site, view, "length")?;
        let (name, prefix) = self.inspect_view_labels(site, view, length, kind, classes)?;
        let zero = self.inspect_number(0.0, site);
        let empty = if frame.hidden {
            self.inspect_bool(false, site)
        } else {
            self.inspect_bin(site, BinOp::Eq, length, zero, HirType::Bool)
        };
        self.inspect_enter(frame, view, empty, Format::View { name, prefix })?;
        let output = self.inspect_output(site);
        let remaining = self.inspect_view_elements(frame, view, length, output, false)?;
        if frame.hidden {
            let width = self.view_property(site, view, "BYTES_PER_ELEMENT")?;
            let byte_length = self.view_property(site, view, "byteLength")?;
            let byte_offset = self.view_property(site, view, "byteOffset")?;
            let buffer = self.view_property(site, view, "buffer")?;
            let buffer_length = self.buffer_property(site, buffer, "byteLength")?;
            return self.inspect_call(
                site,
                "inspectHiddenViewLeave",
                vec![
                    frame.state,
                    frame.depth,
                    output,
                    prefix,
                    remaining,
                    width,
                    length,
                    byte_length,
                    byte_offset,
                    buffer_length,
                ],
            );
        }
        self.inspect_call(
            site,
            "inspectViewLeave",
            vec![frame.state, frame.depth, output, prefix, remaining],
        )
    }

    fn inspect_view_labels(
        &mut self,
        site: NodeId,
        view: ValueId,
        length: ValueId,
        kind: ElementKind,
        classes: &ViewClasses,
    ) -> Result<(ValueId, ValueId), Diagnostic> {
        let base = self.inspect_text(kind.name(), site);
        let mut subclasses: Vec<_> = classes
            .iter()
            .filter(|class| class.element == kind)
            .collect();
        if subclasses.is_empty() {
            let prefix = self.inspect_call(site, "inspectCollectionLabel", vec![base, length])?;
            return Ok((base, prefix));
        }
        // JVM instanceof includes subclasses, so test the most derived class
        // before any of its ancestors. Native descriptors give the same answer.
        subclasses.sort_by_cached_key(|class| {
            let mut parents = 0;
            let mut base = class.base;
            while let Some(parent) = base.and_then(|id| classes.get(id)) {
                parents += 1;
                base = parent.base;
            }
            std::cmp::Reverse(parents)
        });
        let origin = self.origin(site);
        let erased = self.erased(view, Absent::Impossible, &origin);
        let join = self.new_block();
        for class in subclasses {
            let matches = self.push(
                OpKind::InstanceOf {
                    value: erased,
                    classes: vec![class.class],
                    test: ClassTest::Class,
                },
                HirType::Bool,
                origin.clone(),
            );
            let (yes, next) = (self.new_block(), self.new_block());
            self.inspect_branch(matches, yes, next);
            self.switch_to(yes);
            let name = self.inspect_text(&class.name, site);
            self.inspect_jump(join, vec![name]);
            self.switch_to(next);
        }
        let no_subclass = self.inspect_text("", site);
        self.inspect_jump(join, vec![no_subclass]);
        let name = self.push_block_param(join, TEXT, origin);
        self.switch_to(join);
        let display = self.inspect_call(site, "inspectViewDisplayName", vec![name, base])?;
        let prefix = self.inspect_call(site, "inspectViewLabel", vec![name, base, length])?;
        Ok((display, prefix))
    }

    pub(super) fn inspect_buffer(
        &mut self,
        frame: Frame,
        buffer: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let site = frame.site;
        let origin = self.origin(site);
        let name = self.inspect_text("ArrayBuffer", site);
        let no = self.inspect_bool(false, site);
        let identity =
            self.inspect_enter(frame, buffer, no, Format::Named { name, prefix: name })?;
        let detached = self.buffer_property(site, buffer, "detached")?;
        let (gone, attached) = (self.new_block(), self.new_block());
        self.inspect_branch(detached, gone, attached);
        self.switch_to(gone);
        let text = self.inspect_call(
            site,
            "inspectDetachedBufferLeave",
            vec![frame.state, identity, frame.depth, name],
        )?;
        self.terminate(super::Terminator::Return(Some(text)));
        self.switch_to(attached);

        let length = self.buffer_property(site, buffer, "byteLength")?;
        let zero = self.inspect_number(0.0, site);
        let kind = self.inspect_number(f64::from(ElementKind::Uint8), site);
        let bytes = self.call_runtime(
            "nts_view_new",
            vec![buffer, zero, length, kind, no],
            HirType::Managed(ManagedType::View(ElementKind::Uint8)),
            &origin,
        );
        self.guard_allocated_view(site, bytes)?;
        let hex = self.inspect_output(site);
        let remaining = self.inspect_view_elements(frame, bytes, length, hex, true)?;
        self.inspect_call(
            site,
            "inspectBufferLeave",
            vec![
                frame.state,
                identity,
                frame.depth,
                hex,
                length,
                remaining,
                name,
            ],
        )
    }

    fn inspect_view_elements(
        &mut self,
        frame: Frame,
        view: ValueId,
        length: ValueId,
        output: ValueId,
        hex: bool,
    ) -> Result<ValueId, Diagnostic> {
        let site = frame.site;
        let origin = self.origin(site);
        let (head, in_range, end) = (self.new_block(), self.new_block(), self.new_block());
        let index = self.push_block_param(head, HirType::NUMBER, origin.clone());
        let limit = self.inspect_call(site, "inspectArrayLimit", vec![])?;
        let zero = self.inspect_number(0.0, site);
        let one = self.inspect_number(1.0, site);
        self.inspect_jump(head, vec![zero]);
        self.switch_to(head);
        let has_index = self.inspect_bin(site, BinOp::Lt, index, length, HirType::Bool);
        let has_room = self.inspect_bin(site, BinOp::Lt, index, limit, HirType::Bool);
        let next = self.inspect_bin(site, BinOp::BitAnd, has_index, has_room, HirType::Bool);
        self.inspect_branch(next, in_range, end);
        self.switch_to(in_range);
        let element = self.view_read(view, index, &origin);
        let text = if hex {
            self.inspect_call(site, "inspectByte", vec![element])?
        } else {
            self.inspected(site, element)?
        };
        self.inspect_append(site, output, text);
        let next = self.inspect_bin(site, BinOp::Add, index, one, HirType::NUMBER);
        self.inspect_jump(head, vec![next]);
        self.switch_to(end);
        Ok(self.inspect_bin(site, BinOp::Sub, length, index, HirType::NUMBER))
    }
}
