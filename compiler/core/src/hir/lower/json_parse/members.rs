//! The positional and discriminated shapes JSON can distinguish within a
//! single tape kind.

use nts_semantic_schema::JsText;

use super::{ENTRY, Kind, Literals, Position, Read, Reading, STRING, key_table, plan::listed};
use crate::hir::{
    ArrayFill, BinOp, BlockId, HirType, ManagedType, OpKind, Origin, ValueId, lower::FuncBuilder,
};

impl FuncBuilder<'_> {
    pub(super) fn read_tuple_body(
        &mut self,
        context: Reading,
        at: ValueId,
        positions: &[Position],
        have: &HirType,
        origin: &Origin,
    ) -> ValueId {
        let tuple = self.new_json_tuple(context, at, positions.len(), have, origin);
        let array = matches!(have, HirType::Managed(ManagedType::Array(_)));
        let mut cursor = self.read_add(at, ENTRY, origin);
        for (index, position) in (0_u32..).zip(positions) {
            let value = self.read_value(context, cursor, &position.slot, &position.ty, origin);
            self.store_tuple_position(tuple, index, value, array, origin);
            cursor = self.tape_next(context.tape, cursor, origin);
        }
        tuple
    }

    pub(super) fn new_json_tuple(
        &mut self,
        context: Reading,
        at: ValueId,
        size: usize,
        have: &HirType,
        origin: &Origin,
    ) -> ValueId {
        let kind = self.tape_entry(context.tape, at, 0.0, origin);
        self.read_only(context, (at, kind), Kind::Array, "an array", origin);
        let count = self.tape_entry(context.tape, at, 2.0, origin);
        let length = u32::try_from(size).unwrap_or(u32::MAX);
        let matches = self.read_is(count, f64::from(length), origin);
        let (good, bad) = (self.new_block(), self.new_block());
        self.read_branch(matches, good, bad);
        self.switch_to(bad);
        self.read_fail(context, at, &format!("a tuple of length {length}"), origin);
        self.switch_to(good);
        let array = matches!(have, HirType::Managed(ManagedType::Array(_)));
        if array {
            self.push(
                OpKind::ArrayNew {
                    length: count,
                    fill: ArrayFill::Filled,
                    region: None,
                },
                have.clone(),
                origin.clone(),
            )
        } else {
            self.allocate(have.clone(), origin)
        }
    }

    pub(super) fn store_tuple_position(
        &mut self,
        tuple: ValueId,
        index: u32,
        value: ValueId,
        array: bool,
        origin: &Origin,
    ) {
        if array {
            let index = self.read_number(f64::from(index), origin);
            self.push(
                OpKind::ArraySet {
                    array: tuple,
                    index,
                    value,
                    checked: false,
                },
                HirType::Void,
                origin.clone(),
            );
        } else {
            self.field_set(tuple, index, value, origin);
        }
    }

    pub(super) fn read_missing(
        &mut self,
        context: Reading,
        at: ValueId,
        name: &str,
        origin: &Origin,
    ) {
        let key = self.push(OpKind::ConstString(name.into()), STRING, origin.clone());
        let message = self.runtime_call(
            "nts_json_missing",
            vec![context.text, context.tape, at, key],
            STRING,
            origin.clone(),
        );
        self.read_store_failure(context, message, origin);
        self.read_give_up(context, origin);
    }

    pub(super) fn read_tagged(
        &mut self,
        context: Reading,
        (at, kind): (ValueId, ValueId),
        key: &str,
        arms: &[(Vec<Literals>, Read)],
        expected: &str,
        origin: &Origin,
    ) -> ValueId {
        self.read_only(context, (at, kind), Kind::Object, expected, origin);
        let tag = self.find_tag(context, at, key, origin);
        let blocks: Vec<_> = arms.iter().map(|_| self.new_block()).collect();
        self.select_tag(context, tag, arms, &blocks, origin);
        let join = self.new_block();
        let result = self.push_block_param(join, HirType::Erased, origin.clone());
        for ((_, read), block) in arms.iter().zip(blocks) {
            self.switch_to(block);
            let arm = self.read_one(context, (at, kind), read, expected, origin);
            let arm = self.read_hold(arm, &HirType::Erased, origin);
            self.read_jump(join, vec![arm]);
        }
        self.switch_to(join);
        result
    }

    /// The last occurrence of the discriminator, like any JSON property.
    fn find_tag(&mut self, context: Reading, at: ValueId, key: &str, origin: &Origin) -> ValueId {
        let end = self.tape_entry(context.tape, at, 1.0, origin);
        let first = self.read_add(at, ENTRY, origin);
        let absent = self.read_number(-1.0, origin);
        let hint = self.read_number(0.0, origin);
        let keys = self.push(
            OpKind::ConstString(JsText::from_utf16(key_table(
                [key.encode_utf16().collect()].into_iter(),
            ))),
            STRING,
            origin.clone(),
        );
        let head = self.new_block();
        let cursor = self.push_block_param(head, HirType::NUMBER, origin.clone());
        let found = self.push_block_param(head, HirType::NUMBER, origin.clone());
        self.read_jump(head, vec![first, absent]);
        self.switch_to(head);
        let has_key = self.read_compare(BinOp::Lt, cursor, end, origin);
        let (test, done) = (self.new_block(), self.new_block());
        self.read_branch(has_key, test, done);
        self.switch_to(test);
        let which = self.runtime_call(
            "nts_json_key_index",
            vec![context.text, context.tape, cursor, keys, hint],
            HirType::NUMBER,
            origin.clone(),
        );
        let is_tag = self.read_is(which, 0.0, origin);
        let value = self.read_add(cursor, ENTRY, origin);
        let next = self.tape_next(context.tape, value, origin);
        let (matched, skipped) = (self.new_block(), self.new_block());
        self.read_branch(is_tag, matched, skipped);
        self.switch_to(matched);
        self.read_jump(head, vec![next, value]);
        self.switch_to(skipped);
        self.read_jump(head, vec![next, found]);
        self.switch_to(done);
        let missing = self.read_is(found, -1.0, origin);
        let (bad, good) = (self.new_block(), self.new_block());
        self.read_branch(missing, bad, good);
        self.switch_to(bad);
        self.read_missing(context, at, key, origin);
        self.switch_to(good);
        found
    }

    fn select_tag(
        &mut self,
        context: Reading,
        at: ValueId,
        arms: &[(Vec<Literals>, Read)],
        blocks: &[BlockId],
        origin: &Origin,
    ) {
        let kind = self.tape_entry(context.tape, at, 0.0, origin);
        let mut strings = Vec::new();
        let mut numbers = Vec::new();
        let tags = arms
            .iter()
            .zip(blocks)
            .flat_map(|((tags, _), &block)| tags.iter().map(move |tag| (tag, block)));
        for (tag, block) in tags {
            match tag {
                Literals::Truth(truth) => {
                    let tag = if *truth { Kind::True } else { Kind::False };
                    self.read_tag_branch(kind, f64::from(tag as i32), block, origin);
                }
                Literals::Strings(values) => {
                    strings.extend(values.iter().map(|value| (value, block)));
                }
                Literals::Numbers(values) => {
                    numbers.extend(values.iter().map(|value| (value.0, block)));
                }
            }
        }
        if !strings.is_empty() {
            self.select_string_tag(context, (at, kind), &strings, origin);
        }
        if !numbers.is_empty() {
            let is_number = self.read_is(kind, f64::from(Kind::Number as i32), origin);
            let (compare, other) = (self.new_block(), self.new_block());
            self.read_branch(is_number, compare, other);
            self.switch_to(compare);
            let number = self.runtime_call(
                "nts_json_number",
                vec![context.text, context.tape, at],
                HirType::NUMBER,
                origin.clone(),
            );
            for (value, block) in numbers {
                self.read_tag_branch(number, value, block, origin);
            }
            self.read_jump(other, Vec::new());
            self.switch_to(other);
        }
        let expected = listed(
            arms.iter()
                .flat_map(|(tags, _)| tags)
                .flat_map(Literals::spelled)
                .collect(),
        );
        self.read_fail(context, at, &expected, origin);
    }

    fn select_string_tag(
        &mut self,
        context: Reading,
        (at, kind): (ValueId, ValueId),
        strings: &[(&JsText, BlockId)],
        origin: &Origin,
    ) {
        let is_string = self.read_is(kind, f64::from(Kind::String as i32), origin);
        let (compare, other) = (self.new_block(), self.new_block());
        self.read_branch(is_string, compare, other);
        self.switch_to(compare);
        let table = self.push(
            OpKind::ConstString(JsText::from_utf16(key_table(
                strings
                    .iter()
                    .map(|(text, _)| text.encode_utf16().collect()),
            ))),
            STRING,
            origin.clone(),
        );
        let hint = self.read_number(-1.0, origin);
        let which = self.runtime_call(
            "nts_json_key_index",
            vec![context.text, context.tape, at, table, hint],
            HirType::NUMBER,
            origin.clone(),
        );
        for (index, &(_, arm)) in (0_u32..).zip(strings) {
            self.read_tag_branch(which, f64::from(index), arm, origin);
        }
        self.read_jump(other, Vec::new());
        self.switch_to(other);
    }

    fn read_tag_branch(&mut self, value: ValueId, matched: f64, target: BlockId, origin: &Origin) {
        let is = self.read_is(value, matched, origin);
        let other = self.new_block();
        self.read_branch(is, target, other);
        self.switch_to(other);
    }
}
