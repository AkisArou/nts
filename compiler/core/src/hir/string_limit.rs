//! The language's limit on a string's length, and how a program asks whether
//! an operation that builds a string passed it.
//!
//! An operation that would build a string longer than the limit ([`StringLimit`])
//! throws `RangeError: Invalid string length` in node, before it allocates and
//! before anything evaluated after it. Here the operation refuses instead: a
//! concatenation, an append (`nts_str_append` and its siblings), a fused copy
//! (`str.concat.parts`) or a bounded join answers the refused string
//! ([`OpKind::RefusedString`]) and builds nothing, and the program compares
//! the answer with it and throws on that edge (`lower::string_lengths`). A
//! grown string's capacity never passes the limit, so only growth refuses,
//! and once an append is inlined its answer is the string it was given on the
//! path with room: the test costs that path nothing.
//!
//! A refusal carries: an operation handed a refused string in a position that
//! only measures it ([`carries`]) refuses too, so one test at the end of a
//! run of such operations tests them all ([`super::refusal_spans`]).
//!
//! The test is `eq %built, refused` on a string-building operation's answer.
//! Passes that replace the operation carry the test with it ([`refused`]).
//! The native backends emit it as a test of the answer's length past the
//! limit, which only the refused string has: the length is in the header the
//! operation just wrote, where an address compare keeps the refused string's
//! address live in a register across the run.

use super::{BinOp, BlockId, Func, Op, OpKind, ValueId};

/// Maximum string length in UTF-16 code units: node's limit on 64-bit hosts,
/// and the only default of a program's [`StringLimit`]. The C runtime's
/// `NTS_STRING_LIMIT` falls back to the same number, which its crate's tests
/// check.
pub const MAX_STRING_LENGTH: u32 = 536_870_888;

/// The limit a program is built for: [`MAX_STRING_LENGTH`], except in a test
/// that builds a program for a smaller one to reach it cheaply
/// ([`super::Options::string_limit`]). Lowering reads it once and records it
/// on [`super::Program::string_limit`], where every pass and backend reads it:
/// the native runtime is compiled for the same limit (`NTS_STRING_LIMIT`), and
/// a program that builds strings links only against a runtime compiled for its
/// own ([`builds_strings`], `NTS_STRING_LIMIT_IS`); the JVM passes it to each
/// refusing helper.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct StringLimit(u32);

impl StringLimit {
    /// A limit of `units` UTF-16 code units, at most [`MAX_STRING_LENGTH`]: a
    /// larger one would build strings node refuses.
    #[must_use]
    pub fn new(units: u32) -> Self {
        assert!(
            units <= MAX_STRING_LENGTH,
            "a string limit of {units} passes the language's {MAX_STRING_LENGTH}"
        );
        Self(units)
    }

    /// The limit, in UTF-16 code units.
    #[must_use]
    pub fn units(self) -> u32 {
        self.0
    }
}

impl Default for StringLimit {
    fn default() -> Self {
        Self(MAX_STRING_LENGTH)
    }
}

/// The string whose refusal `op` tests, if `op` is such a test: `eq %built,
/// refused`, of what an operation built or a block parameter that one of its
/// predecessors passes it.
#[must_use]
pub fn refused(func: &Func, op: &Op) -> Option<ValueId> {
    match op.kind {
        OpKind::Binary {
            op: BinOp::Eq,
            lhs,
            rhs,
        } if matches!(
            func.values.get(rhs.0 as usize).map(|it| &it.kind),
            Some(OpKind::RefusedString)
        ) && (func.values.get(lhs.0 as usize).is_some_and(|tested| {
            matches!(tested.kind, OpKind::BlockParam(_)) || builds_a_string(tested)
        }) || primitive_conversion_text(func, lhs)) =>
        {
            Some(lhs)
        }
        _ => None,
    }
}

/// A descriptor's ordinary conversion can forward an array's or an error's
/// string refusal as a tagged string. Lowering tests that arm after unpacking.
fn primitive_conversion_text(func: &Func, text: ValueId) -> bool {
    let Some(OpKind::Unerase { value, .. }) = func.values.get(text.0 as usize).map(|op| &op.kind)
    else {
        return false;
    };
    matches!(
        &func.value(*value).kind,
        OpKind::Call {
            callee: super::Callee::External(name), ..
        } if name == "nts_to_primitive"
    )
}

/// Whether some live operation of `func` tests `value` for refusal.
#[must_use]
pub fn tested_for_refusal(func: &Func, value: ValueId) -> bool {
    func.blocks
        .iter()
        .flat_map(|block| &block.ops)
        .any(|&op| refused(func, func.value(op)) == Some(value))
}

/// Whether `value`, a string-building operation's answer, can be the refused
/// string: whether the lengths it builds from are not known to stay within
/// the limit. A backend builds such an operation with its runtime's refusing
/// helper; one whose lengths are known needs no test and builds without it.
#[must_use]
pub fn may_refuse(limit: StringLimit, func: &Func, value: ValueId) -> bool {
    let limit = f64::from(limit.units());
    super::memory::storage::string_span(func, value)
        .is_none_or(|span| span.hi.is_nan() || span.hi > limit)
}

/// Whether `op`, handed the refused string in each of the operand positions
/// `refused` names, refuses in turn without reading a unit of it: an operand
/// it only measures. The appended string of an append or a concatenation is
/// one; the string a slice, an index or a JSON quote reads is not.
pub(super) fn carries(op: &Op, refused: impl Fn(ValueId) -> bool) -> bool {
    let measured: &[usize] = match &op.kind {
        OpKind::Binary {
            op: BinOp::Concat,
            lhs,
            rhs,
        } => return refused(*lhs) || refused(*rhs),
        OpKind::ConcatParts(parts) => return parts.iter().any(|part| refused(*part)),
        OpKind::Call {
            callee: super::Callee::External(name),
            ..
        } => match name.as_str() {
            "nts_concat" | "nts_str_append" | "nts_str_concat_grown" => &[0, 1],
            "nts_str_append_number"
            | "nts_str_concat_number"
            | "nts_str_append_char_code"
            | "nts_str_concat_char_code"
            | "nts_str_append_at"
            | "nts_str_concat_at"
            | "nts_str_append_char_at"
            | "nts_str_concat_char_at"
            | "nts_str_append_slice"
            | "nts_str_concat_slice"
            | "nts_str_append_json_quoted"
            | "nts_str_concat_json_quoted" => &[0],
            _ => &[],
        },
        _ => &[],
    };
    let OpKind::Call { args, .. } = &op.kind else {
        return false;
    };
    let mut any = false;
    for (at, &arg) in args.iter().enumerate() {
        if refused(arg) {
            if !measured.contains(&at) {
                return false;
            }
            any = true;
        }
    }
    any
}

/// An operation that can refuse past the limit and answer the refused string.
fn builds_a_string(op: &Op) -> bool {
    match &op.kind {
        OpKind::Binary {
            op: BinOp::Concat, ..
        }
        | OpKind::ConcatParts(_) => true,
        // The runtime forwards a printer's refusal to the conversion that
        // called it, unread (`nts_value_to_string`): an error's printer
        // builds `name: message` untested ([`untested`]).
        OpKind::Call {
            callee: super::Callee::External(name),
            ..
        } if matches!(
            name.as_str(),
            "nts_value_to_string" | "nts_value_to_implicit_string" | "nts_to_primitive"
        ) =>
        {
            true
        }
        OpKind::Call {
            callee: super::Callee::External(name),
            ..
        } => refuses(name),
        // A function that answers its own refusal untested: a destination
        // variant, where an append it makes for its caller refuses
        // (`destinations`), a JSON writer or an error's printer.
        OpKind::Call {
            callee: super::Callee::Direct(_),
            ..
        } => op.ty == super::HirType::Managed(super::ManagedType::String),
        _ => false,
    }
}

/// Where a value that may be the refused string reaches anything but a test
/// of it, an operation that carries it ([`carries`]) or a function's answer,
/// as `(function, value)`: an untested refusal, which a later operation would
/// read as a string with no units behind it.
///
/// A string-building operation's answer may be the refused string where its
/// lengths are not known to stay within the limit ([`may_refuse`]). So may
/// what carries it, a block parameter it is passed to, a parameter of the
/// function a call passes it to, and the answer of every call to a function
/// that returns it. Lowering tests each string it builds where it builds it
/// unless that string goes only where it is carried: a JSON writer's `out`
/// and answer, the error printer's answer, which the runtime forwards to the
/// conversion that tests it, and a destination variant's. An exported
/// function's answer goes to the host, which tests nothing.
#[must_use]
pub fn untested(program: &super::Program) -> Vec<(usize, ValueId)> {
    let mut search = Untested::new(program, false);
    search.run();
    search.finish()
}

/// Drop each refusal test of a value nothing can refuse: a call of a
/// function that never answers a refusal (a class's own `toString`, once a
/// conversion is a direct call of it), a conversion's text where no printer
/// answers one (`nts_value_to_string`), or a constant a conversion folded to.
/// The test throws on a branch that is then never taken, and simplification
/// removes it.
///
/// What may be refused is [`untested`]'s search, which here also follows a
/// printer's answer through the runtime to every conversion that forwards it.
///
/// A conversion keeps its test when the runtime may print the value by
/// joining its elements, whatever the program's own printers do. This
/// includes a typed array view received through an erased operand
/// (`lower::printed::may_print_joined_text`).
pub(super) fn settle(
    program: &mut super::Program,
    prints_joined_text: impl Fn(&Func, ValueId) -> bool,
) {
    let refusable = {
        let mut search = Untested::new(program, true);
        search.run();
        search.refusable
    };
    for (at, func) in program.funcs.iter_mut().enumerate() {
        let dead: Vec<ValueId> = func
            .blocks
            .iter()
            .flat_map(|block| &block.ops)
            .copied()
            .filter(|&id| match func.value(id).kind {
                OpKind::Binary {
                    op: BinOp::Eq,
                    lhs,
                    rhs,
                } => {
                    matches!(func.value(rhs).kind, OpKind::RefusedString)
                        && !refusable[at].contains(&lhs)
                        && !primitive_conversion_text(func, lhs)
                        && match &func.value(lhs).kind {
                            OpKind::Call {
                                callee: super::Callee::External(name),
                                args,
                                ..
                            } if matches!(
                                name.as_str(),
                                "nts_value_to_string" | "nts_value_to_implicit_string"
                            ) =>
                            {
                                !args
                                    .iter()
                                    .any(|&operand| prints_joined_text(func, operand))
                            }
                            OpKind::Call {
                                callee: super::Callee::External(name),
                                ..
                            } => !refuses(name),
                            OpKind::Binary {
                                op: BinOp::Concat, ..
                            }
                            | OpKind::ConcatParts(_) => false,
                            _ => true,
                        }
                }
                _ => false,
            })
            .collect();
        for test in dead {
            func.values[test.0 as usize].kind = OpKind::ConstBool(false);
        }
    }
}

/// Where a value is read: by a placed operation, in its block, or by a
/// block's terminator.
#[derive(Clone, Copy)]
enum Use {
    Op(ValueId, usize),
    Ends(usize),
}

impl Use {
    const fn block(self) -> usize {
        match self {
            Self::Op(_, block) | Self::Ends(block) => block,
        }
    }
}

/// The reads and passing test edges of each value, and the block dominators.
struct Shape {
    uses: rustc_hash::FxHashMap<ValueId, Vec<Use>>,
    dominators: Vec<Option<BlockId>>,
    passed: rustc_hash::FxHashMap<ValueId, Vec<usize>>,
}

type CallSites<'a> = rustc_hash::FxHashMap<&'a str, Vec<(usize, ValueId)>>;

struct Untested<'a> {
    program: &'a super::Program,
    functions: rustc_hash::FxHashMap<&'a str, usize>,
    callers: Option<CallSites<'a>>,
    shapes: Vec<Option<Shape>>,
    refusable: Vec<rustc_hash::FxHashSet<ValueId>>,
    answers: Vec<bool>,
    pending: Vec<(usize, ValueId)>,
    found: Vec<(usize, ValueId)>,
    /// Whether a printer's answer reaches the conversions the runtime
    /// forwards it to; once one does, it has.
    forwarded: Option<bool>,
    /// Whether fixed-field error printers can build `name: message` past
    /// the limit ([`super::lower::errors_can_refuse`]). Accessor printers
    /// read call results, so their concatenations use the general analysis.
    printers_refuse: bool,
}

impl<'a> Untested<'a> {
    fn new(program: &'a super::Program, forwarded: bool) -> Self {
        let count = program.funcs.len();
        Self {
            program,
            functions: program
                .funcs
                .iter()
                .enumerate()
                .map(|(at, func)| (func.name.as_str(), at))
                .collect(),
            callers: None,
            shapes: std::iter::repeat_with(|| None).take(count).collect(),
            refusable: vec![rustc_hash::FxHashSet::default(); count],
            answers: vec![false; count],
            pending: Vec::new(),
            found: Vec::new(),
            forwarded: forwarded.then_some(false),
            printers_refuse: super::lower::errors_can_refuse(program),
        }
    }

    fn run(&mut self) {
        let limit = self.program.string_limit;
        let printers: rustc_hash::FxHashSet<&str> = if self.printers_refuse {
            rustc_hash::FxHashSet::default()
        } else {
            self.program
                .printing_functions()
                .filter(|name| !super::lower::is_accessor_error_printer(name))
                .collect()
        };
        for (at, func) in self.program.funcs.iter().enumerate() {
            if printers.contains(func.name.as_str()) {
                continue;
            }
            // Every bound lowering could rely on, however long the chain
            // that carries it; a length nothing bounds is unbounded.
            let mut spans = super::memory::storage::StringSpans::new(func);
            let units = f64::from(limit.units());
            let mut longest = |part: ValueId| {
                spans.of(part).map_or(f64::INFINITY, |span| {
                    if span.hi.is_nan() {
                        f64::INFINITY
                    } else {
                        span.hi
                    }
                })
            };
            for &id in func.blocks.iter().flat_map(|block| &block.ops) {
                let op = func.value(id);
                // A string that is not refused is within the limit, so a
                // concatenation refuses only where its operands' bounds can
                // pass it together: `"" + s` cannot.
                let builds = match &op.kind {
                    OpKind::Binary {
                        op: BinOp::Concat,
                        lhs,
                        rhs,
                    } => longest(*lhs).min(units) + longest(*rhs).min(units) > units,
                    OpKind::ConcatParts(parts) => {
                        parts
                            .iter()
                            .map(|&part| longest(part).min(units))
                            .sum::<f64>()
                            > units
                    }
                    OpKind::Call {
                        callee: super::Callee::External(name),
                        ..
                    } => refuses(name),
                    _ => false,
                };
                if builds && longest(id) > units {
                    self.reach(at, id);
                }
            }
        }
        while let Some((at, value)) = self.pending.pop() {
            self.follow(at, value);
        }
    }

    fn finish(mut self) -> Vec<(usize, ValueId)> {
        self.found
            .sort_unstable_by_key(|&(at, value)| (at, value.0));
        self.found.dedup_by_key(|&mut (at, value)| (at, value.0));
        self.found
    }

    fn reach(&mut self, at: usize, value: ValueId) {
        if self.refusable[at].insert(value) {
            self.pending.push((at, value));
        }
    }

    fn shape(&mut self, at: usize) -> &Shape {
        let program = self.program;
        let func = &program.funcs[at];
        self.shapes[at].get_or_insert_with(|| {
            let mut uses: rustc_hash::FxHashMap<ValueId, Vec<Use>> =
                rustc_hash::FxHashMap::default();
            let mut entries = vec![0; func.blocks.len()];
            let mut tests = Vec::new();
            for (index, block) in func.blocks.iter().enumerate() {
                for &id in &block.ops {
                    for operand in super::operands_of(&func.value(id).kind) {
                        uses.entry(operand).or_default().push(Use::Op(id, index));
                    }
                }
                for operand in super::operands_of_terminator(&block.terminator) {
                    uses.entry(operand).or_default().push(Use::Ends(index));
                }
                for target in super::verify::successors_with_rejections(func, block) {
                    if let Some(entered) = entries.get_mut(target.0 as usize) {
                        *entered += 1;
                    }
                }
                if let super::Terminator::Branch {
                    cond, else_target, ..
                } = block.terminator
                    && let Some(value) = refused(func, func.value(cond))
                {
                    tests.push((value, else_target.0 as usize));
                }
            }
            let mut passed = rustc_hash::FxHashMap::<_, Vec<_>>::default();
            for (value, target) in tests {
                if entries.get(target) == Some(&1) {
                    passed.entry(value).or_default().push(target);
                }
            }
            let dominators = if passed.is_empty() {
                Vec::new()
            } else {
                let reachable = super::verify::reachable_blocks(func);
                // A rejection can reach a reader before a later guard runs.
                // It can also be the only way into a handler with its own guard.
                super::verify::dominators_with_rejections(func, &reachable)
            };
            Shape {
                uses,
                dominators,
                passed,
            }
        })
    }

    /// The reads of `value` in function `at` that a test of it does not
    /// precede: a read on the edge a test passes, or in a block that edge
    /// alone enters and that block's dominance, has seen a string that is not
    /// the refused one.
    fn untested_uses(&mut self, at: usize, value: ValueId) -> Vec<Use> {
        let shape = self.shape(at);
        let Some(reads) = shape.uses.get(&value) else {
            return Vec::new();
        };
        let Some(passed) = shape.passed.get(&value) else {
            return reads.clone();
        };
        let dominated = |mut block: usize| loop {
            if passed.contains(&block) {
                return true;
            }
            match shape.dominators.get(block).copied().flatten() {
                Some(parent) => block = parent.0 as usize,
                None => return false,
            }
        };
        reads
            .iter()
            .copied()
            .filter(|read| !dominated(read.block()))
            .collect()
    }

    fn follow(&mut self, at: usize, value: ValueId) {
        let program = self.program;
        let func = &program.funcs[at];
        for read in self.untested_uses(at, value) {
            match read {
                Use::Op(id, _) => {
                    let op = func.value(id);
                    match &op.kind {
                        _ if refused(func, op) == Some(value) => {}
                        OpKind::Retain(_) | OpKind::Release(_) => {}
                        OpKind::Return(_) => self.answer(at, value),
                        _ if carries(op, |operand| operand == value) => self.reach(at, id),
                        OpKind::Call {
                            callee: super::Callee::Direct(name),
                            args,
                            ..
                        } if let Some(&callee) = self.functions.get(name.as_str()) => {
                            for (position, _) in
                                args.iter().enumerate().filter(|(_, arg)| **arg == value)
                            {
                                self.reach_parameter(callee, position);
                            }
                        }
                        _ => self.found.push((at, value)),
                    }
                }
                Use::Ends(index) => match &func.blocks[index].terminator {
                    super::Terminator::Return(_) => self.answer(at, value),
                    super::Terminator::Jump { target, args } => {
                        self.reach_block_params(at, *target, args, value);
                    }
                    super::Terminator::Branch {
                        cond,
                        then_target,
                        then_args,
                        else_target,
                        else_args,
                    } => {
                        if *cond == value {
                            self.found.push((at, value));
                        }
                        // The test's own branch throws on one edge and has
                        // passed it on the other.
                        if refused(func, func.value(*cond)) != Some(value) {
                            self.reach_block_params(at, *then_target, then_args, value);
                            self.reach_block_params(at, *else_target, else_args, value);
                        }
                    }
                    _ => self.found.push((at, value)),
                },
            }
        }
    }

    fn reach_block_params(&mut self, at: usize, target: BlockId, args: &[ValueId], value: ValueId) {
        let params = &self.program.funcs[at].blocks[target.0 as usize].params;
        let reached: Vec<ValueId> = args
            .iter()
            .zip(params)
            .filter(|(arg, _)| **arg == value)
            .map(|(_, &param)| param)
            .collect();
        for param in reached {
            self.reach(at, param);
        }
    }

    fn reach_parameter(&mut self, callee: usize, position: usize) {
        let func = &self.program.funcs[callee];
        let parameters: Vec<ValueId> = func
            .values
            .iter()
            .enumerate()
            .filter(|(_, op)| matches!(op.kind, OpKind::Param(p) if p as usize == position))
            .filter_map(|(id, _)| u32::try_from(id).ok().map(ValueId))
            .collect();
        for parameter in parameters {
            self.reach(callee, parameter);
        }
    }

    /// `value` is function `at`'s answer: so is every call's to it.
    fn answer(&mut self, at: usize, value: ValueId) {
        let func = &self.program.funcs[at];
        if func.exported {
            self.found.push((at, value));
        }
        if std::mem::replace(&mut self.answers[at], true) {
            return;
        }
        let program = self.program;
        if self.forwarded == Some(false)
            && program
                .printing_functions()
                .any(|printer| printer == program.funcs[at].name)
        {
            self.forwarded = Some(true);
            for (caller, func) in program.funcs.iter().enumerate() {
                for &id in func.blocks.iter().flat_map(|block| &block.ops) {
                    if matches!(&func.value(id).kind, OpKind::Call {
                        callee: super::Callee::External(name),
                        ..
                    } if matches!(name.as_str(), "nts_value_to_string" | "nts_value_to_implicit_string"))
                    {
                        self.reach(caller, id);
                    }
                }
            }
        }
        let callers = self.callers.get_or_insert_with(|| placed_callers(program));
        if let Some(sites) = callers.get(func.name.as_str()) {
            for &(caller, site) in sites {
                if self.refusable[caller].insert(site) {
                    self.pending.push((caller, site));
                }
            }
        }
    }
}

/// Follow answers back through one index over the placed calls. Programs whose
/// refusing strings never reach an answer do not build it.
fn placed_callers(program: &super::Program) -> CallSites<'_> {
    let mut callers = CallSites::default();
    for (caller, func) in program.funcs.iter().enumerate() {
        for &site in func.blocks.iter().flat_map(|block| &block.ops) {
            if let OpKind::Call {
                callee: super::Callee::Direct(name),
                ..
            } = &func.value(site).kind
            {
                callers.entry(name).or_default().push((caller, site));
            }
        }
    }
    callers
}

/// Whether `program` builds a string past which the runtime could refuse: a
/// concatenation, a fused copy or a call to a refusing helper ([`refuses`]).
/// Only such a program can tell one runtime limit from another, so only such a
/// program names its limit to the linker (`NTS_STRING_LIMIT_IS`); one that
/// builds no string can link without the runtime at all.
#[must_use]
pub fn builds_strings(program: &super::Program) -> bool {
    program.funcs.iter().any(|func| {
        func.blocks.iter().flat_map(|block| &block.ops).any(|&op| {
            let op = func.value(op);
            !matches!(
                op.kind,
                OpKind::Call {
                    callee: super::Callee::Direct(_),
                    ..
                }
            ) && builds_a_string(op)
        })
    })
}

/// A runtime helper that answers the refused string past the limit
/// (`NTS_STRING_LIMIT`).
#[must_use]
pub fn refuses(helper: &str) -> bool {
    matches!(
        helper,
        "nts_concat"
            | "nts_str_append"
            | "nts_str_concat_grown"
            | "nts_str_append_number"
            | "nts_str_concat_number"
            | "nts_str_append_at"
            | "nts_str_concat_at"
            | "nts_str_append_char_at"
            | "nts_str_concat_char_at"
            | "nts_str_append_char_code"
            | "nts_str_concat_char_code"
            | "nts_str_append_slice"
            | "nts_str_concat_slice"
            | "nts_str_append_json_quoted"
            | "nts_str_concat_json_quoted"
            | "nts_array_join_any"
            | "nts_array_join_num_bounded"
            | "nts_array_join_str_bounded"
            | "nts_view_join_bounded"
            | "nts_bigint_view_join_bounded"
            | "nts_json_indent"
    )
}

/// A branch's edge: its target and the arguments it carries.
#[derive(Clone, Copy)]
pub(super) struct Edge<'a> {
    pub(super) target: BlockId,
    pub(super) args: &'a [ValueId],
}

/// Block `at`'s then-edge, where its terminator is a branch.
pub(super) fn then_edge(func: &Func, at: usize) -> Option<Edge<'_>> {
    match &func.blocks[at].terminator {
        super::Terminator::Branch {
            then_target,
            then_args,
            ..
        } => Some(Edge {
            target: *then_target,
            args: then_args,
        }),
        _ => None,
    }
}

/// Whether two refusal tests' then-edges throw the same error to the same
/// place with the same state.
///
/// The same edge, or two throwing blocks that are one block apart from the
/// values each defines itself: the same operations in order, reading the same
/// values from outside, and ending the same way -- a jump to one block with
/// the same arguments, or out of the function. Lowering builds each test's
/// throw from the same template, so two throws to one handler differ only in
/// the arguments, which is exactly where a handler would see a difference.
pub(super) fn same_throw(func: &Func, earlier: Edge<'_>, later: Edge<'_>) -> bool {
    if earlier.args != later.args {
        return false;
    }
    if earlier.target == later.target {
        return true;
    }
    let (a, b) = (
        &func.blocks[earlier.target.0 as usize],
        &func.blocks[later.target.0 as usize],
    );
    if a.params.len() != b.params.len() || a.ops.len() != b.ops.len() {
        return false;
    }
    // The later block's own values, by position, as the earlier block's.
    let mut own: rustc_hash::FxHashMap<ValueId, ValueId> = b
        .params
        .iter()
        .copied()
        .zip(a.params.iter().copied())
        .collect();
    own.extend(b.ops.iter().copied().zip(a.ops.iter().copied()));
    let as_earlier = |value: ValueId| own.get(&value).copied().unwrap_or(value);
    let same_ops = a.ops.iter().zip(&b.ops).all(|(&x, &y)| {
        let (x, y) = (func.value(x), func.value(y));
        let mut kind = y.kind.clone();
        super::simplify::substitute(&mut kind, as_earlier);
        x.ty == y.ty && x.kind == kind
    });
    let mut ends = b.terminator.clone();
    super::simplify::substitute_terminator(&mut ends, as_earlier);
    same_ops && ends == a.terminator
}

/// Where refusal test `test` throws: the then-edge of the branch it decides.
pub(super) fn throw_of(func: &Func, test: ValueId) -> Option<Edge<'_>> {
    (0..func.blocks.len()).find_map(|at| match &func.blocks[at].terminator {
        super::Terminator::Branch { cond, .. } if *cond == test => then_edge(func, at),
        _ => None,
    })
}

/// Whether evaluating `op` can be seen by nothing but its answer: no store, no
/// call into code that could see or change the program's state, and no throw.
/// A stop (`nts_check`, a refused value) ends the program in any order.
pub(super) fn unobservable(op: &Op) -> bool {
    match &op.kind {
        OpKind::Call {
            callee: super::Callee::External(name),
            ..
        } => {
            super::runtime::raising(name) == Some(super::runtime::Raising::NoRaise)
                && super::runtime::cannot_write_authored_bindings(name)
        }
        OpKind::Call { .. } => false,
        OpKind::ArrayGet { .. } => true,
        _ => !super::dce::has_effects(op),
    }
}
