//! Read an untyped JSON value into the ordinary tagged value, array and
//! dictionary layouts. This consumes the same syntax-checked tape as the
//! typed reader. A heap stack records only open parents.

use super::{ENTRY, HEAD, Kind, Reader, STRING, Shape, json_param};
use crate::hir::{
    BlockId,
    lower::{
        ArrayFill, BinOp, Callee, Diagnostic, Func, FuncBuilder, HirType, ManagedType, NodeId,
        OpKind, Origin, Terminator, ValueId,
    },
};

/// The reader of the whole text, and the one of the value at an entry.
pub(super) const READ: &str = "JSON#readValue";
const READ_INNER: &str = "JSON#readInnerValue";

/// Whether `func` is a reader whose result can be taken for another layout:
/// the untyped tree, a dictionary, or an array of tagged slots.
pub(in crate::hir) fn reads_an_open_json(func: &Func) -> bool {
    func.name == READ
        || func.name == READ_INNER
        || (func.name.ends_with(CONTAINER) && is_open_json(&func.return_type))
}

/// How the name of a reader of an array or a dictionary ends.
pub(super) const CONTAINER: &str = ">#jsonRead";

/// Whether a value held as `ty` is a dictionary or an array of tagged slots.
pub(in crate::hir) fn is_open_json(ty: &HirType) -> bool {
    match ty {
        HirType::Managed(ManagedType::Table(..)) => true,
        HirType::Managed(ManagedType::Array(slot)) => tagged(slot),
        _ => false,
    }
}

/// Whether a slot of type `ty` holds its value's tag too.
fn tagged(ty: &HirType) -> bool {
    matches!(ty, HirType::Erased | HirType::PossiblyUndefined(_))
}

/// The name of the reader of a `container` whose elements are read as `element`
/// says, into slots of type `have`. Each way of reading has one type of slot
/// that holds no tag, so only a tagged one is named beside it: a `boolean[]`
/// and a `(boolean | undefined)[]` are read alike into two kinds of array.
pub(super) fn container_reader(container: &str, element: &str, have: &HirType) -> String {
    let slots = if tagged(have) {
        format!(" as {have:?}")
    } else {
        String::new()
    };
    format!("{container}<{element}{slots}{CONTAINER}")
}

#[derive(Clone, Copy)]
struct Scanned {
    text: ValueId,
    tape: ValueId,
}

#[derive(Clone, Copy)]
struct Stack {
    containers: ValueId,
    cursors: ValueId,
}

#[derive(Clone, Copy)]
struct Frame {
    container: ValueId,
    entry: ValueId,
    index: ValueId,
}

impl Frame {
    fn arguments(self, cursor: ValueId) -> Vec<ValueId> {
        vec![cursor, self.container, self.entry, self.index]
    }
}

fn array_of(element: HirType) -> HirType {
    HirType::Managed(ManagedType::Array(Box::new(element)))
}

fn dictionary() -> HirType {
    HirType::Managed(ManagedType::Table(
        Box::new(STRING),
        Box::new(HirType::Erased),
    ))
}

impl FuncBuilder<'_> {
    pub(in crate::hir::lower) fn is_json_parse(&self, callee: NodeId) -> bool {
        self.builtin_global_member(callee)
            .is_some_and(|(global, member)| global.name == "JSON" && member == "parse")
    }

    /// Every parse can raise: on its text, on its conversion to a string, or
    /// on what the text holds.
    pub(in crate::hir::lower) fn json_parse_can_raise(&self, at: NodeId) -> bool {
        self.call_site(at)
            .is_some_and(|call| self.is_json_parse(call.callee))
    }

    pub(in crate::hir::lower) fn lower_untyped_json_parse(
        &mut self,
        id: NodeId,
        arguments: &[NodeId],
    ) -> Result<ValueId, Diagnostic> {
        let text = self.text_to_parse(id, arguments)?;
        let tape = self.json_scanned(id, text)?;
        self.request_json_reader(READ.to_owned(), Shape::Untyped { inner: false }, id);
        Ok(self.push(
            OpKind::Call {
                callee: Callee::Direct(READ.to_owned()),
                args: vec![text, tape],
                frame: None,
            },
            HirType::Erased,
            self.origin(id),
        ))
    }

    /// Ask for the reader [`Self::read_untyped_at`] calls.
    pub(super) fn request_inner_untyped(&mut self, site: NodeId) {
        self.request_json_reader(READ_INNER.to_owned(), Shape::Untyped { inner: true }, site);
    }

    /// The value at the entry `at`, as the untyped tree.
    pub(super) fn read_untyped_at(
        &mut self,
        (text, tape): (ValueId, ValueId),
        at: ValueId,
        origin: &Origin,
    ) -> ValueId {
        self.push(
            OpKind::Call {
                callee: Callee::Direct(READ_INNER.to_owned()),
                args: vec![text, tape, at],
                frame: None,
            },
            HirType::Erased,
            origin.clone(),
        )
    }

    pub(super) fn lower_untyped_reader(&mut self, reader: &Reader, inner: bool) -> Func {
        let origin = self.origin(reader.site);
        let tape_ty = array_of(HirType::NUMBER);
        let mut params = vec![
            json_param("text", &STRING, &origin),
            json_param("tape", &tape_ty, &origin),
        ];
        let text = self.push(OpKind::Param(0), STRING, origin.clone());
        let tape = self.push(OpKind::Param(1), tape_ty, origin.clone());
        let entry = if inner {
            params.push(json_param("at", &HirType::NUMBER, &origin));
            self.push(OpKind::Param(2), HirType::NUMBER, origin.clone())
        } else {
            self.read_number(HEAD, &origin)
        };
        self.read_untyped_body(Scanned { text, tape }, entry, &origin);
        self.finish(reader.name.clone(), params, HirType::Erased, origin, false)
    }

    fn read_untyped_body(&mut self, from: Scanned, entry: ValueId, origin: &Origin) {
        let kind = self.tape_entry(from.tape, entry, 0.0, origin);
        let root = self.untyped_value(from, entry, kind, origin);
        let container = self.untyped_is_container(kind, origin);
        let (opens, returns) = (self.new_block(), self.new_block());
        self.read_branch(container, opens, returns);
        self.switch_to(returns);
        self.terminate(Terminator::Return(Some(root)));

        self.switch_to(opens);
        let first = self.read_add(entry, ENTRY, origin);
        let end = self.tape_entry(from.tape, entry, 1.0, origin);
        let nonempty = self.read_compare(BinOp::Lt, first, end, origin);
        let descend = self.new_block();
        self.read_branch(nonempty, descend, returns);

        self.switch_to(descend);
        let zero = self.read_number(0.0, origin);
        let stack = Stack {
            containers: self.allocate_json_array(zero, HirType::Erased, origin),
            cursors: self.allocate_json_array(zero, HirType::NUMBER, origin),
        };
        let head = self.new_block();
        let cursor = self.push_block_param(head, HirType::NUMBER, origin.clone());
        let frame = Frame {
            container: self.push_block_param(head, HirType::Erased, origin.clone()),
            entry: self.push_block_param(head, HirType::NUMBER, origin.clone()),
            index: self.push_block_param(head, HirType::NUMBER, origin.clone()),
        };
        self.read_jump(
            head,
            Frame {
                container: root,
                entry,
                index: zero,
            }
            .arguments(first),
        );

        self.switch_to(head);
        let end = self.tape_entry(from.tape, frame.entry, 1.0, origin);
        let more = self.read_compare(BinOp::Lt, cursor, end, origin);
        let (member, closed) = (self.new_block(), self.new_block());
        self.read_branch(more, member, closed);

        self.switch_to(closed);
        let length = self.push(
            OpKind::Length(stack.containers),
            HirType::NUMBER,
            origin.clone(),
        );
        let empty = self.read_is(length, 0.0, origin);
        let restore = self.new_block();
        self.read_branch(empty, returns, restore);
        self.switch_to(restore);
        let previous = self.untyped_pop(stack, origin);
        self.read_jump(head, previous.arguments(cursor));

        self.switch_to(member);
        self.read_untyped_member(from, frame, cursor, stack, head, origin);
    }

    fn read_untyped_member(
        &mut self,
        from: Scanned,
        frame: Frame,
        cursor: ValueId,
        stack: Stack,
        head: BlockId,
        origin: &Origin,
    ) {
        let parent_kind = self.tape_entry(from.tape, frame.entry, 0.0, origin);
        let object = self.read_is(parent_kind, f64::from(Kind::Object as i32), origin);
        let (named, indexed, child) = (self.new_block(), self.new_block(), self.new_block());
        let entry = self.push_block_param(child, HirType::NUMBER, origin.clone());
        self.read_branch(object, named, indexed);
        self.switch_to(named);
        let after_key = self.read_add(cursor, ENTRY, origin);
        self.read_jump(child, vec![after_key]);
        self.switch_to(indexed);
        self.read_jump(child, vec![cursor]);

        self.switch_to(child);
        let kind = self.tape_entry(from.tape, entry, 0.0, origin);
        let value = self.untyped_value(from, entry, kind, origin);
        self.store_untyped_member(from, frame, (object, cursor), value, origin);

        let next = self.read_add(entry, ENTRY, origin);
        let index = self.read_add(frame.index, 1.0, origin);
        let frame = Frame { index, ..frame };
        let container = self.untyped_is_container(kind, origin);
        let (opens, advances) = (self.new_block(), self.new_block());
        self.read_branch(container, opens, advances);
        self.switch_to(advances);
        self.read_jump(head, frame.arguments(next));

        self.switch_to(opens);
        let end = self.tape_entry(from.tape, entry, 1.0, origin);
        let nonempty = self.read_compare(BinOp::Lt, next, end, origin);
        let descend = self.new_block();
        self.read_branch(nonempty, descend, advances);
        self.switch_to(descend);
        self.untyped_push(stack, frame, origin);
        let zero = self.read_number(0.0, origin);
        self.read_jump(
            head,
            Frame {
                container: value,
                entry,
                index: zero,
            }
            .arguments(next),
        );
    }

    fn store_untyped_member(
        &mut self,
        from: Scanned,
        frame: Frame,
        (object, cursor): (ValueId, ValueId),
        value: ValueId,
        origin: &Origin,
    ) {
        let (named, indexed, stored) = (self.new_block(), self.new_block(), self.new_block());
        self.read_branch(object, named, indexed);
        self.switch_to(named);
        let ty = dictionary();
        let into = self.push(OpKind::unerase(frame.container), ty.clone(), origin.clone());
        let key = self.json_scalar(from, cursor, "nts_json_string", STRING, origin);
        let key = self.read_hold(key, &HirType::Erased, origin);
        self.keyed_call(
            "nts_map_set",
            &ty,
            vec![into, key, value],
            HirType::Void,
            origin.clone(),
        );
        self.read_jump(stored, Vec::new());

        self.switch_to(indexed);
        let ty = array_of(HirType::Erased);
        let array = self.push(OpKind::unerase(frame.container), ty, origin.clone());
        self.push(
            OpKind::ArraySet {
                array,
                index: frame.index,
                value,
                checked: false,
            },
            HirType::Void,
            origin.clone(),
        );
        self.read_jump(stored, Vec::new());
        self.switch_to(stored);
    }

    fn untyped_is_container(&mut self, kind: ValueId, origin: &Origin) -> ValueId {
        let first_scalar = self.read_number(f64::from(Kind::String as i32), origin);
        self.read_compare(BinOp::Lt, kind, first_scalar, origin)
    }

    fn untyped_value(
        &mut self,
        from: Scanned,
        entry: ValueId,
        kind: ValueId,
        origin: &Origin,
    ) -> ValueId {
        let end = self.new_block();
        let result = self.push_block_param(end, HirType::Erased, origin.clone());
        for wanted in [
            Kind::Object,
            Kind::Array,
            Kind::String,
            Kind::Number,
            Kind::True,
            Kind::False,
        ] {
            let is = self.read_is(kind, f64::from(wanted as i32), origin);
            let (reads, other) = (self.new_block(), self.new_block());
            self.read_branch(is, reads, other);
            self.switch_to(reads);
            let value = match wanted {
                Kind::Object => self.new_json_table(dictionary(), origin),
                Kind::Array => {
                    let count = self.tape_entry(from.tape, entry, 2.0, origin);
                    self.allocate_json_array(count, HirType::Erased, origin)
                }
                Kind::String => self.json_scalar(from, entry, "nts_json_string", STRING, origin),
                Kind::Number => {
                    self.json_scalar(from, entry, "nts_json_number", HirType::NUMBER, origin)
                }
                Kind::True | Kind::False | Kind::Null => self.push(
                    OpKind::ConstBool(matches!(wanted, Kind::True)),
                    HirType::Bool,
                    origin.clone(),
                ),
            };
            let erased = self.read_hold(value, &HirType::Erased, origin);
            self.read_jump(end, vec![erased]);
            self.switch_to(other);
        }
        let null = self.push(OpKind::ConstNull, HirType::Erased, origin.clone());
        self.read_jump(end, vec![null]);
        self.switch_to(end);
        result
    }

    /// An empty dictionary of type `ty`, whose keys are strings.
    pub(super) fn new_json_table(&mut self, ty: HirType, origin: &Origin) -> ValueId {
        let kind = self.read_number(f64::from(crate::hir::tables::STRING), origin);
        self.push(
            OpKind::Call {
                callee: Callee::External("nts_table_new".to_owned()),
                args: vec![kind],
                frame: None,
            },
            ty,
            origin.clone(),
        )
    }

    pub(super) fn allocate_json_array(
        &mut self,
        length: ValueId,
        element: HirType,
        origin: &Origin,
    ) -> ValueId {
        self.push(
            OpKind::ArrayNew {
                length,
                fill: ArrayFill::Filled,
                region: None,
            },
            array_of(element),
            origin.clone(),
        )
    }

    fn json_scalar(
        &mut self,
        from: Scanned,
        at: ValueId,
        helper: &str,
        ty: HirType,
        origin: &Origin,
    ) -> ValueId {
        self.runtime_call(helper, vec![from.text, from.tape, at], ty, origin.clone())
    }

    fn untyped_push(&mut self, stack: Stack, frame: Frame, origin: &Origin) {
        self.runtime_call(
            "nts_array_push_value",
            vec![stack.containers, frame.container],
            HirType::NUMBER,
            origin.clone(),
        );
        for cursor in [frame.entry, frame.index] {
            self.runtime_call(
                "nts_array_push",
                vec![stack.cursors, cursor],
                HirType::NUMBER,
                origin.clone(),
            );
        }
    }

    fn untyped_pop(&mut self, stack: Stack, origin: &Origin) -> Frame {
        let container = self.runtime_call(
            "nts_array_pop_value",
            vec![stack.containers],
            HirType::Erased,
            origin.clone(),
        );
        let index = self.runtime_call(
            "nts_array_pop",
            vec![stack.cursors],
            HirType::NUMBER,
            origin.clone(),
        );
        let entry = self.runtime_call(
            "nts_array_pop",
            vec![stack.cursors],
            HirType::NUMBER,
            origin.clone(),
        );
        Frame {
            container,
            entry,
            index,
        }
    }
}
