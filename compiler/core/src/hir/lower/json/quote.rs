//! `QuoteJSONString`: the writer that quotes a string.

use super::{Cx, STRING, ascii_escapes};
use crate::hir::lower::{BinOp, BlockId, FuncBuilder, HirType, OpKind, ValueId};

impl FuncBuilder<'_> {
    /// `QuoteJSONString`: the runtime's kernel where the backend provides
    /// one, else a loop over the code units that copies each one that needs
    /// no escape and escapes the rest -- `\"`, `\\`, the five short forms,
    /// `\u00XX` for another control, `\uXXXX` for a surrogate with no
    /// partner. The test is `Provided`, which each backend's preparation
    /// answers, so the arm a backend cannot run is pruned before it emits.
    pub(super) fn json_quote_body(&mut self, out: ValueId, string: ValueId, cx: &Cx) -> ValueId {
        let kernel = self.new_block();
        let fallback = self.new_block();
        let end = self.new_block();
        let ended = self.push_block_param(end, STRING, cx.origin.clone());

        let has = self.json_has_kernel("nts_json_quote", cx);
        self.json_branch(has, (kernel, Vec::new()), (fallback, Vec::new()));

        self.switch_to(kernel);
        let text = self.runtime_call("nts_json_quote", vec![string], STRING, cx.origin.clone());
        let quoted = self.json_concat(out, text, cx);
        self.json_jump(end, vec![quoted]);

        self.switch_to(fallback);
        self.json_quote_append(out, string, end, cx);
        self.switch_to(end);
        ended
    }

    fn json_has_kernel(&mut self, name: &str, cx: &Cx) -> ValueId {
        let provided = self.push(OpKind::Provided(name.to_owned()), STRING, cx.origin.clone());
        let function = self.push(
            OpKind::ConstString("function".into()),
            STRING,
            cx.origin.clone(),
        );
        self.push(
            OpKind::Binary {
                op: BinOp::Eq,
                lhs: provided,
                rhs: function,
            },
            HirType::Bool,
            cx.origin.clone(),
        )
    }

    fn json_quote_append(&mut self, out: ValueId, string: ValueId, end: BlockId, cx: &Cx) {
        let kernel = self.new_block();
        let fallback = self.new_block();
        let name = "nts_str_append_json_quoted";
        let has = self.json_has_kernel(name, cx);
        self.json_branch(has, (kernel, Vec::new()), (fallback, Vec::new()));
        self.switch_to(kernel);
        let quoted = self.runtime_call(name, vec![out, string], STRING, cx.origin.clone());
        self.json_jump(end, vec![quoted]);
        self.switch_to(fallback);
        self.json_quote_loop(out, string, end, cx);
    }

    #[allow(clippy::too_many_lines)]
    fn json_quote_loop(&mut self, out: ValueId, string: ValueId, end: BlockId, cx: &Cx) {
        // The fallback's blocks, each with its parameters: the output so far
        // `o`, the index after the unit `j`, the unit `u`, and in `pair` the
        // unit after it `v`; `head` and `ascii` also start the walk.
        let opened = self.json_text(out, "\"", cx);
        let length = self.push(OpKind::Length(string), HirType::NUMBER, cx.origin.clone());
        let zero = self.json_number(0.0, cx);
        let table = self.push(
            OpKind::ConstString(ascii_escapes().into()),
            STRING,
            cx.origin.clone(),
        );
        let block = |this: &mut Self, count: usize| {
            let block = this.new_block();
            let mut params = vec![this.push_block_param(block, STRING, cx.origin.clone())];
            for _ in 1..count {
                params.push(this.push_block_param(block, HirType::NUMBER, cx.origin.clone()));
            }
            (block, params)
        };
        let (head, head_p) = block(self, 2);
        let (unit, unit_p) = block(self, 2);
        let (ascii, ascii_p) = block(self, 3);
        let (plain, plain_p) = block(self, 3);
        let (escaped, escaped_p) = block(self, 4);
        let (short, short_p) = block(self, 3);
        let (control, control_p) = block(self, 3);
        let (wide, wide_p) = block(self, 3);
        let (surrogate, surrogate_p) = block(self, 3);
        let (high, high_p) = block(self, 3);
        let (next, next_p) = block(self, 3);
        let (pair, pair_p) = block(self, 4);
        let (lone, lone_p) = block(self, 3);
        let (hex, hex_p) = block(self, 3);
        let (closed, closed_p) = block(self, 1);
        self.json_jump(head, vec![opened, zero]);

        // head(o, i): more units, or close.
        self.switch_to(head);
        let more = self.push(
            OpKind::Binary {
                op: BinOp::Lt,
                lhs: head_p[1],
                rhs: length,
            },
            HirType::Bool,
            cx.origin.clone(),
        );
        self.json_branch(more, (unit, head_p.clone()), (closed, vec![head_p[0]]));

        // unit(o, i): read it; ASCII is decided by the table.
        self.switch_to(unit);
        let u = self.json_unit(string, unit_p[1], cx);
        let j = self.json_add(unit_p[1], 1.0, cx);
        let is_ascii = self.json_compare(BinOp::Lt, u, 128.0, cx);
        let args = vec![unit_p[0], j, u];
        self.json_branch(is_ascii, (ascii, args.clone()), (wide, args));

        // ascii(o, j, u): `0` in the table is the unit itself.
        self.switch_to(ascii);
        let k = self.json_unit(table, ascii_p[2], cx);
        let is_plain = self.json_compare(BinOp::Eq, k, f64::from(b'0'), cx);
        let mut with_k = ascii_p.clone();
        with_k.push(k);
        self.json_branch(is_plain, (plain, ascii_p), (escaped, with_k));

        // plain(o, j, u): the unit as it is.
        self.switch_to(plain);
        let copied = self.runtime_call(
            "nts_string_from_char_code",
            vec![plain_p[2]],
            STRING,
            cx.origin.clone(),
        );
        let written = self.json_concat(plain_p[0], copied, cx);
        self.json_jump(head, vec![written, plain_p[1]]);

        // escaped(o, j, u, k): `u` in the table is `\u00XX`.
        self.switch_to(escaped);
        let is_hex = self.json_compare(BinOp::Eq, escaped_p[3], f64::from(b'u'), cx);
        self.json_branch(
            is_hex,
            (control, escaped_p[..3].to_vec()),
            (short, vec![escaped_p[0], escaped_p[1], escaped_p[3]]),
        );

        // short(o, j, k): `\` and the table's letter.
        self.switch_to(short);
        let slashed = self.json_text(short_p[0], "\\", cx);
        let letter = self.runtime_call(
            "nts_string_from_char_code",
            vec![short_p[2]],
            STRING,
            cx.origin.clone(),
        );
        let written = self.json_concat(slashed, letter, cx);
        self.json_jump(head, vec![written, short_p[1]]);

        // control(o, j, u): `\u00` and two digits, one of them a `0` below 16.
        self.switch_to(control);
        let below_sixteen = self.json_compare(BinOp::Lt, control_p[2], 16.0, cx);
        let (one_digit, two_digits) = (self.new_block(), self.new_block());
        self.json_branch(
            below_sixteen,
            (one_digit, Vec::new()),
            (two_digits, Vec::new()),
        );
        self.switch_to(one_digit);
        let padded = self.json_text(control_p[0], "\\u000", cx);
        self.json_jump(hex, vec![padded, control_p[1], control_p[2]]);
        self.switch_to(two_digits);
        let padded = self.json_text(control_p[0], "\\u00", cx);
        self.json_jump(hex, vec![padded, control_p[1], control_p[2]]);

        // wide(o, j, u): only a surrogate can need an escape.
        self.switch_to(wide);
        let below = self.json_compare(BinOp::Lt, wide_p[2], 55296.0, cx);
        let in_range = self.new_block();
        self.json_branch(below, (plain, wide_p.clone()), (in_range, Vec::new()));
        self.switch_to(in_range);
        let above = self.json_compare(BinOp::Gt, wide_p[2], 57343.0, cx);
        self.json_branch(above, (plain, wide_p.clone()), (surrogate, wide_p));

        // surrogate(o, j, u): a low one here has no high one before it.
        self.switch_to(surrogate);
        let is_high = self.json_compare(BinOp::Lt, surrogate_p[2], 56320.0, cx);
        self.json_branch(is_high, (high, surrogate_p.clone()), (lone, surrogate_p));

        // high(o, j, u): a partner needs a next unit.
        self.switch_to(high);
        let has_next = self.push(
            OpKind::Binary {
                op: BinOp::Lt,
                lhs: high_p[1],
                rhs: length,
            },
            HirType::Bool,
            cx.origin.clone(),
        );
        self.json_branch(has_next, (next, high_p.clone()), (lone, high_p));

        // next(o, j, u): the next unit is the partner when it is a low one.
        self.switch_to(next);
        let v = self.json_unit(string, next_p[1], cx);
        let low_enough = self.json_compare(BinOp::Ge, v, 56320.0, cx);
        let at_most = self.new_block();
        self.json_branch(low_enough, (at_most, Vec::new()), (lone, next_p.clone()));
        self.switch_to(at_most);
        let is_low = self.json_compare(BinOp::Le, v, 57343.0, cx);
        let mut with_v = next_p.clone();
        with_v.push(v);
        self.json_branch(is_low, (pair, with_v), (lone, next_p));

        // pair(o, j, u, v): both units as they are, and past the second.
        self.switch_to(pair);
        let first = self.runtime_call(
            "nts_string_from_char_code",
            vec![pair_p[2]],
            STRING,
            cx.origin.clone(),
        );
        let written = self.json_concat(pair_p[0], first, cx);
        let second = self.runtime_call(
            "nts_string_from_char_code",
            vec![pair_p[3]],
            STRING,
            cx.origin.clone(),
        );
        let written = self.json_concat(written, second, cx);
        let after = self.json_add(pair_p[1], 1.0, cx);
        self.json_jump(head, vec![written, after]);

        // lone(o, j, u): `\u` and four digits, which a surrogate always has.
        self.switch_to(lone);
        let slashed = self.json_text(lone_p[0], "\\u", cx);
        self.json_jump(hex, vec![slashed, lone_p[1], lone_p[2]]);

        // hex(o, j, u): the unit's lowercase hexadecimal digits.
        self.switch_to(hex);
        let sixteen = self.json_number(16.0, cx);
        let digits = self.runtime_call(
            "nts_number_to_string_radix",
            vec![hex_p[2], sixteen],
            STRING,
            cx.origin.clone(),
        );
        let written = self.json_concat(hex_p[0], digits, cx);
        self.json_jump(head, vec![written, hex_p[1]]);

        // closed(o): the closing quote.
        self.switch_to(closed);
        let written = self.json_text(closed_p[0], "\"", cx);
        self.json_jump(end, vec![written]);
    }
}
