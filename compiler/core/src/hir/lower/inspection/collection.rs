use super::super::iterable_walks::{TABLE_CURSOR, Walk};
use super::{
    Absent, BinOp, Diagnostic, Frame, FuncBuilder, HirType, ManagedType, OpKind, Shape, TypeId,
    TypeKind, ValueId, tags,
};

impl FuncBuilder<'_> {
    /// The new value has not reached a binding or another call, so there is
    /// no child to describe even if the constructor's inferred type is any.
    pub(super) fn fresh_empty_inspected_collection(
        &self,
        site: super::NodeId,
        held: &HirType,
    ) -> Option<&'static str> {
        let kind = match held {
            HirType::Managed(ManagedType::Map(..)) => "Map",
            HirType::Managed(ManagedType::Set(_)) => "Set",
            _ => return None,
        };
        let original =
            nts_semantic_schema::walk::through_value_wrappers(self.snapshot, site).unwrap_or(site);
        let call = self.invocation(original)?;
        let global = self.checked_global_reference(call.callee)?;
        (call.construct
            && global.library == nts_semantic_schema::Library::Es
            && global.name == kind
            && call.arguments(self).is_empty())
        .then_some(kind)
    }

    pub(super) fn inspect_collection_types(&self, source: Option<TypeId>) -> [Option<TypeId>; 2] {
        let Some(source) = source else {
            return [None; 2];
        };
        let mut arguments = self.parts_of(source).present.into_iter().filter_map(|ty| {
            if !matches!(
                self.snapshot.provided_name(ty),
                Some("Map" | "ReadonlyMap" | "Set" | "ReadonlySet")
            ) {
                return None;
            }
            let args = self.snapshot.type_arguments.get(&ty)?;
            Some([args.first().copied(), args.get(1).copied()])
        });
        let first = arguments.next().unwrap_or([None; 2]);
        if arguments.all(|args| args == first) {
            first
        } else {
            [None; 2]
        }
    }

    pub(super) fn inspect_collection(
        &mut self,
        frame: Frame,
        collection: ValueId,
        shape: &Shape,
    ) -> Result<ValueId, Diagnostic> {
        let site = frame.site;
        let origin = self.origin(site);
        let absence = |ty: Option<TypeId>, repr: &HirType| {
            ty.map_or(Absent::Impossible, |ty| {
                self.absence_of_type(ty, repr, false)
            })
        };
        let (kind, walk) = match &shape.held {
            HirType::Managed(ManagedType::Map(key, value)) => (
                "Map",
                Walk::Entries {
                    key: key.as_ref().clone(),
                    value: value.as_ref().clone(),
                    value_absent: absence(shape.children[1], value),
                    value_read: "nts_map_value_at",
                },
            ),
            HirType::Managed(ManagedType::Set(element)) => (
                "Set",
                Walk::Table {
                    read: "nts_map_key_at",
                    element: element.as_ref().clone(),
                    absent: absence(shape.children[0], element),
                },
            ),
            _ => unreachable!("collection inspection requires a Map or Set"),
        };
        let length = self.push(OpKind::Length(collection), HirType::NUMBER, origin);
        let zero = self.inspect_number(0.0, site);
        let empty = self.inspect_bin(site, BinOp::Eq, length, zero, HirType::Bool);
        let name = self.inspect_text(kind, site);
        let prefix = self.inspect_call(site, "inspectCollectionLabel", vec![name, length])?;
        let identity = self.inspect_enter(
            frame,
            collection,
            empty,
            super::Format::Named { name, prefix },
        )?;
        let output = self.inspect_output(site);
        let children = self.inspect_deeper(frame);
        self.inspect_collection_entries(
            children,
            (collection, length),
            (&walk, shape.children, kind),
            output,
        )?;
        self.inspect_call(
            site,
            "inspectNamedLeave",
            vec![frame.state, identity, frame.depth, output, prefix],
        )
    }

    fn inspect_collection_entries(
        &mut self,
        children: Frame,
        (collection, length): (ValueId, ValueId),
        (walk, sources, kind): (&Walk, [Option<TypeId>; 2], &str),
        output: ValueId,
    ) -> Result<(), Diagnostic> {
        let site = children.site;
        let origin = self.origin(site);
        let zero = self.inspect_number(0.0, site);
        let one = self.inspect_number(1.0, site);
        let limit = self.inspect_call(site, "inspectArrayLimit", vec![])?;
        let first = self.first_table_cursor(collection, &origin);
        let (head, in_range, end) = (self.new_block(), self.new_block(), self.new_block());
        let cursor = self.push_block_param(head, TABLE_CURSOR, origin.clone());
        let count = self.push_block_param(head, HirType::NUMBER, origin.clone());
        self.inspect_jump(head, vec![first, zero]);
        self.switch_to(head);
        let live = self.table_cursor_is_live(cursor, &origin);
        let room = self.inspect_bin(site, BinOp::Lt, count, limit, HirType::Bool);
        let next = self.inspect_bin(site, BinOp::BitAnd, live, room, HirType::Bool);
        self.inspect_branch(next, in_range, end);
        self.switch_to(in_range);

        let values = self.read_element(walk, collection, cursor, &origin)?;
        let entry = self.inspect_collection_child(children, values[0], sources[0], kind)?;
        let entry = if let Some(&value) = values.get(1) {
            let value = self.inspect_collection_child(children, value, sources[1], kind)?;
            self.inspect_call(site, "inspectMapEntry", vec![entry, value])?
        } else {
            entry
        };
        self.inspect_append(site, output, entry);
        let next = self.advance(walk, collection, cursor, &origin)?;
        let more = self.inspect_bin(site, BinOp::Add, count, one, HirType::NUMBER);
        self.inspect_jump(head, vec![next, more]);
        self.switch_to(end);

        let remaining = self.inspect_bin(site, BinOp::Sub, length, count, HirType::NUMBER);
        let has_more = self.inspect_bin(site, BinOp::Gt, remaining, zero, HirType::Bool);
        let (tail, done) = (self.new_block(), self.new_block());
        self.inspect_branch(has_more, tail, done);
        self.switch_to(tail);
        let text = self.inspect_call(site, "inspectRemaining", vec![remaining])?;
        self.inspect_append(site, output, text);
        self.inspect_jump(done, vec![]);
        self.switch_to(done);
        Ok(())
    }

    fn inspect_collection_child(
        &mut self,
        frame: Frame,
        value: ValueId,
        source: Option<TypeId>,
        kind: &str,
    ) -> Result<ValueId, Diagnostic> {
        let held = &self.values[value.0 as usize].ty;
        if *held == HirType::Erased
            && source.is_none_or(|ty| {
                matches!(
                    self.snapshot.types[ty.0 as usize].kind,
                    TypeKind::Any | TypeKind::Unknown
                )
            })
        {
            return Err(self.unsupported(
                frame.site,
                &format!("console inspection of an erased {kind} entry without its managed layout"),
            ));
        }
        let absent = if tags::payload_is_a_reference(held) {
            source.map_or(Absent::Impossible, |ty| {
                self.absence_of_type(ty, held, false)
            })
        } else {
            Absent::Impossible
        };
        self.inspect_child(frame, value, source, absent)
    }
}
