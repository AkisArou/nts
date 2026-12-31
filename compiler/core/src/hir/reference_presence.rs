//! Whether a string reference can be null where it is read.
//!
//! A reference and its absence share one representation: `string | null` is
//! a `managed<str>` like `string`, and the null pointer is the absence. So a
//! value's HIR type cannot say that it holds a string, and nothing that reads
//! a string's header before the program would have read it -- a load moved to
//! a loop's entry ([`super::string_units`]) -- may assume one. This module is
//! the one owner of that question: a value is **present** only when this
//! analysis proves that every value which can reach it is a string.
//!
//! # Why the declared type is not the proof
//!
//! Every boundary into a declared-present type checks or refuses: `x!` and
//! `x as string` test for null (`nts_assertion_failed`), and an erased value
//! passed where a `string` is declared is refused at compile time. What is
//! left is storage nobody wrote: a method the constructor calls before it
//! stores a field reads the allocator's zero, and that null then reaches any
//! `s: string` parameter through a plain call with no check. Node runs such a
//! program normally whenever it never reads the string. So the declaration
//! is an input to nothing here; only what reaches a slot is.
//!
//! # The rules
//!
//! Unknown is absent: every path not listed below is absent, so a new
//! operation, callee or slot is absent until a rule here says otherwise.
//!
//! A value of type `managed<str>` is present when it is:
//!
//! 1. a string constant or template, or a concatenation (`concat`,
//!    `str.concat.parts`): each makes a string;
//! 2. the result of a runtime helper in [`MAKES_A_STRING`], which returns a
//!    string it made or was handed, never null;
//! 3. the result of a direct call to a program function whose every returned
//!    value is present and whose declared result admits no absence
//!    ([`super::Func::result_absent`] is `Impossible`). A declared `string |
//!    null` result is absent whatever the body returns. A virtual, closure or
//!    native call's result is absent;
//! 4. a parameter of a function that only direct calls written in the program
//!    enter ([`super::reachable::entered_only_directly`]), where every such
//!    call passes a present argument. A root's, a callback's, a dispatch
//!    row's, a closure body's or any other indirectly entered function's
//!    parameters are absent;
//! 5. a read of a string field whose storage ([`super::fields::StorageGroups`])
//!    every store fills with a present value, which no `OpenFieldSet` arm
//!    names, which no caller outside the program can reach
//!    ([`super::exposure`]), and which every allocation of every layout
//!    sharing it fills before the object can be observed ([`Ready`]);
//! 6. a read of a `const` global the module's evaluation writes once
//!    ([`super::own::settled_globals`]) with a present value. A read before
//!    that store is the temporal dead zone, where node throws a
//!    `ReferenceError` at the read itself;
//! 7. a block parameter whose every incoming argument is present.
//!
//! An argument, stored value or returned value is present at its use when it
//! is present by the rules above, or when the use is dominated by proof
//! about that value in this function ([`Guards`]): the non-null edge of a
//! test against `null` or `undefined`, or a read of its units or length,
//! which would have stopped on a null.
//!
//! Everything else is absent, including an element of an array, a `Map` or a
//! `Set`, an unerased value, a `catch` binding (a block parameter fed by a
//! thrown value), a value a generator or `async` function resumes with, and a
//! helper's result outside [`MAKES_A_STRING`].
//!
//! # The fixpoint
//!
//! Greatest: every slot -- a parameter, a result, a field's storage, a global
//! -- starts present, and a slot that some reaching value fails is removed.
//! Removal only grows, over finitely many slots, so the iteration ends; it
//! ends at the largest assignment every constraint holds under. A cycle
//! (recursion, mutual recursion, a field that feeds itself) keeps presence
//! only while nothing absent enters it, and one absent input anywhere on it
//! removes the whole cycle on the following rounds.

use rustc_hash::{FxHashMap, FxHashSet};

use super::fields::StorageGroups;
use super::reachable::Roots;
use super::{
    BinOp, BlockId, Callee, Func, HirType, ManagedType, OpKind, Program, Terminator, ValueId,
};

const STRING: HirType = HirType::Managed(ManagedType::String);

/// Runtime helpers whose string result is never null: each returns a string
/// it allocated, a static one, or one of its string arguments.
pub(super) const MAKES_A_STRING: &[&str] = &[
    "nts_bigint_to_string",
    "nts_bool_to_string",
    "nts_concat",
    "nts_concat_into",
    "nts_number_to_string",
    "nts_number_to_string_into",
    "nts_number_to_string_radix",
    "nts_str_char_at",
    "nts_str_char_at_into",
    "nts_str_concat_at",
    "nts_str_concat_char_at",
    "nts_str_concat_char_code",
    "nts_str_concat_grown",
    "nts_str_concat_number",
    "nts_str_concat_slice",
    "nts_str_append",
    "nts_str_append_at",
    "nts_str_append_char_code",
    "nts_str_pad_end",
    "nts_str_pad_start",
    "nts_str_repeat",
    "nts_str_slice",
    "nts_str_slice_into",
    "nts_str_substring",
    "nts_str_substring_into",
    "nts_str_to_locale_lower_case",
    "nts_str_to_locale_upper_case",
    "nts_str_to_lower_case",
    "nts_str_to_upper_case",
    "nts_str_trim",
    "nts_string_from_char_code",
    "nts_string_from_char_code_into",
    "nts_string_from_code_point",
    "nts_string_from_code_point_into",
    "nts_value_to_implicit_string",
    "nts_value_to_string",
];

/// The present string values of every function.
#[derive(Debug, Default)]
pub struct Presence(FxHashMap<String, FxHashSet<ValueId>>);

impl Presence {
    /// Whether `value` is present wherever it is defined.
    #[must_use]
    pub fn holds(&self, func: &Func, value: ValueId) -> bool {
        self.0
            .get(&func.name)
            .is_some_and(|values| values.contains(&value))
    }
}

/// A whole-program slot a reference can reach through.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Slot {
    Param(usize, u32),
    Return(usize),
    Field(usize),
    Global(u32),
}

/// Analyze the program as it is now.
#[must_use]
pub fn analyze(program: &Program, roots: Roots<'_>) -> Presence {
    let bodies: Vec<_> = program.funcs.iter().collect();
    solve(&World::of(program, roots, &bodies))
}

/// Analyze retained bodies on the source program's stable declaration slots.
/// Source entry and exposure rules stay conservative. A global with no writer
/// in this view cannot supply a present value.
pub(super) fn analyze_selected(program: &Program, roots: Roots<'_>, bodies: &[&Func]) -> Presence {
    let mut world = World::of(program, roots, bodies);
    let writes: FxHashSet<_> = bodies
        .iter()
        .flat_map(|&func| placed(func).map(move |id| &func.value(id).kind))
        .filter_map(|kind| match kind {
            OpKind::GlobalSet { global, .. } => Some(*global),
            _ => None,
        })
        .collect();
    world.globals.retain(|global| writes.contains(global));
    solve(&world)
}

fn solve(world: &World<'_>) -> Presence {
    let guards: Vec<Guards> = world.bodies.iter().map(|func| Guards::of(func)).collect();
    let mut absent = world.absent_by_shape();
    loop {
        let local: Vec<FxHashSet<ValueId>> = world
            .bodies
            .iter()
            .zip(&guards)
            .enumerate()
            .map(|(at, (func, guards))| world.local(at, func, guards, &absent))
            .collect();
        let before = absent.len();
        for (at, func) in world.bodies.iter().enumerate() {
            world.constrain(at, func, &guards[at], &local[at], &mut absent);
        }
        if absent.len() == before {
            return Presence(
                world
                    .bodies
                    .iter()
                    .zip(local)
                    .map(|(func, values)| (func.name.clone(), values))
                    .collect(),
            );
        }
    }
}

/// What the rules read about the whole program, once.
struct World<'p> {
    program: &'p Program,
    bodies: &'p [&'p Func],
    by_name: FxHashMap<&'p str, usize>,
    direct: FxHashSet<String>,
    storage: StorageGroups<'p>,
    /// Storage groups no slot rule can hold present: exposed, an open
    /// write's, or not filled before publication.
    closed: FxHashSet<usize>,
    globals: FxHashSet<u32>,
}

impl<'p> World<'p> {
    fn of(program: &'p Program, roots: Roots<'_>, bodies: &'p [&'p Func]) -> Self {
        let by_name = bodies
            .iter()
            .enumerate()
            .map(|(at, func)| (func.name.as_str(), at))
            .collect();
        let storage = StorageGroups::build(program);
        let outward = super::reachable::root_names(program, roots)
            .into_iter()
            .chain(super::reachable::callback_names(program))
            .collect();
        let exposure = super::exposure::analyze(&storage, &outward);
        let mut closed: FxHashSet<usize> = exposure
            .fields
            .iter()
            .filter_map(|&(layout, field)| storage.of(layout, field))
            .collect();
        for func in bodies {
            for op in placed(func) {
                if let OpKind::OpenFieldSet { arms, .. } = &func.values[op.0 as usize].kind {
                    for arm in arms {
                        let ty = HirType::Managed(ManagedType::Object(arm.ty));
                        closed.extend(group(&storage, &ty, arm.field));
                    }
                }
            }
        }
        closed.extend(Ready::unfilled(program, bodies, &storage));
        Self {
            program,
            bodies,
            by_name,
            direct: super::reachable::entered_only_directly(program, roots),
            storage,
            closed,
            globals: super::own::settled_globals(program),
        }
    }

    /// The slots absent before any value is asked: those no store can make
    /// present.
    fn absent_by_shape(&self) -> FxHashSet<Slot> {
        let mut absent = FxHashSet::default();
        for (at, func) in self.bodies.iter().enumerate() {
            if !self.direct.contains(&func.name) {
                for (index, param) in (0..).zip(&func.params) {
                    if param.ty == STRING {
                        absent.insert(Slot::Param(at, index));
                    }
                }
            }
            if func.result_absent != super::Absent::Impossible {
                absent.insert(Slot::Return(at));
            }
        }
        absent.extend(self.closed.iter().map(|&group| Slot::Field(group)));
        for (at, global) in (0..).zip(&self.program.globals) {
            if global.ty == STRING && !self.globals.contains(&at) {
                absent.insert(Slot::Global(at));
            }
        }
        absent
    }

    /// The values of one function present under `absent`, block parameters
    /// by their own optimistic fixpoint.
    fn local(
        &self,
        at: usize,
        func: &Func,
        guards: &Guards,
        absent: &FxHashSet<Slot>,
    ) -> FxHashSet<ValueId> {
        let mut present: FxHashSet<ValueId> = FxHashSet::default();
        let mut params: Vec<(BlockId, usize, ValueId)> = Vec::new();
        for (index, block) in func.blocks.iter().enumerate() {
            let id = block_id(index);
            for (slot, &param) in block.params.iter().enumerate() {
                if func.values[param.0 as usize].ty == STRING {
                    present.insert(param);
                    params.push((id, slot, param));
                }
            }
            for &op in &block.ops {
                let value = &func.values[op.0 as usize];
                if value.ty == STRING && self.makes(at, func, &value.kind, absent) {
                    present.insert(op);
                }
            }
        }
        if params.is_empty() {
            return present;
        }
        let incoming = super::loops::predecessors(func);
        loop {
            let mut changed = false;
            for &(block, slot, param) in &params {
                if !present.contains(&param) {
                    continue;
                }
                let fed = incoming[block.0 as usize].iter().all(|(from, args)| {
                    args.get(slot).is_some_and(|&arg| {
                        present.contains(&arg) || guards.at_end(func, arg, *from)
                    })
                });
                // A block no edge enters with arguments -- a handler's thrown
                // value, a resumption -- is fed by nothing this can see.
                if !fed || incoming[block.0 as usize].is_empty() {
                    present.remove(&param);
                    changed = true;
                }
            }
            if !changed {
                return present;
            }
        }
    }

    /// Rules 1 to 6, for the operation that defines a value.
    fn makes(&self, at: usize, func: &Func, kind: &OpKind, absent: &FxHashSet<Slot>) -> bool {
        match kind {
            OpKind::ConstString(_)
            | OpKind::ConstTemplate { .. }
            | OpKind::ConcatParts(_)
            | OpKind::Binary {
                op: BinOp::Concat, ..
            } => true,
            OpKind::Call {
                callee: Callee::External(name),
                ..
            } => MAKES_A_STRING.contains(&name.as_str()),
            OpKind::Call {
                callee: Callee::Direct(name),
                ..
            } => self
                .by_name
                .get(name.as_str())
                .is_some_and(|&callee| !absent.contains(&Slot::Return(callee))),
            OpKind::Param(index) => !absent.contains(&Slot::Param(at, *index)),
            OpKind::FieldGet { object, field } => {
                group(&self.storage, &func.values[object.0 as usize].ty, *field)
                    .is_some_and(|group| !absent.contains(&Slot::Field(group)))
            }
            OpKind::GlobalGet(global) => !absent.contains(&Slot::Global(*global)),
            _ => false,
        }
    }

    /// Remove every slot a value of this function fails.
    fn constrain(
        &self,
        at: usize,
        func: &Func,
        guards: &Guards,
        local: &FxHashSet<ValueId>,
        absent: &mut FxHashSet<Slot>,
    ) {
        let present = |value: ValueId, block: BlockId, position: usize| {
            local.contains(&value) || guards.at(func, value, block, position)
        };
        for (index, block) in func.blocks.iter().enumerate() {
            let id = block_id(index);
            for (position, &op) in block.ops.iter().enumerate() {
                match &func.values[op.0 as usize].kind {
                    OpKind::Call {
                        callee: Callee::Direct(name),
                        args,
                        ..
                    } => {
                        let Some(&callee) = self.by_name.get(name.as_str()) else {
                            continue;
                        };
                        // A parameter the call passes nothing for is absent.
                        for (index, param) in (0..).zip(&self.bodies[callee].params) {
                            if param.ty == STRING
                                && !args
                                    .get(index as usize)
                                    .is_some_and(|&arg| present(arg, id, position))
                            {
                                absent.insert(Slot::Param(callee, index));
                            }
                        }
                    }
                    OpKind::FieldSet {
                        object,
                        field,
                        value,
                    } if func.values[value.0 as usize].ty == STRING
                        && !present(*value, id, position) =>
                    {
                        let ty = &func.values[object.0 as usize].ty;
                        if let Some(group) = group(&self.storage, ty, *field) {
                            absent.insert(Slot::Field(group));
                        }
                    }
                    OpKind::GlobalSet { global, value }
                        if func.values[value.0 as usize].ty == STRING
                            && !present(*value, id, position) =>
                    {
                        absent.insert(Slot::Global(*global));
                    }
                    _ => {}
                }
            }
            if let Terminator::Return(Some(value)) = block.terminator
                && func.return_type == STRING
                && !local.contains(&value)
                && !guards.at_end(func, value, id)
            {
                absent.insert(Slot::Return(at));
            }
        }
    }
}

fn group(storage: &StorageGroups<'_>, ty: &HirType, field: u32) -> Option<usize> {
    storage.of(storage.layouts.of(ty)?, field)
}

fn block_id(index: usize) -> BlockId {
    BlockId(u32::try_from(index).unwrap_or(u32::MAX))
}

fn placed(func: &Func) -> impl Iterator<Item = ValueId> + '_ {
    func.blocks.iter().flat_map(|block| &block.ops).copied()
}

/// Where a function proves a reference present on its own: the non-null edge
/// of a test against `null` or `undefined`, and a read of a string's units or
/// length, after which a null would have stopped the program.
pub(super) struct Guards {
    idom: Vec<Option<BlockId>>,
    /// Per value, each block whose ops from that position on (and every
    /// block that block dominates) see it present.
    from: FxHashMap<ValueId, Vec<(BlockId, usize)>>,
}

impl Guards {
    pub(super) fn of(func: &Func) -> Self {
        let reachable = super::verify::reachable_blocks(func);
        let idom = super::verify::dominators(func, &reachable);
        let mut from: FxHashMap<ValueId, Vec<(BlockId, usize)>> = FxHashMap::default();
        let incoming = super::loops::predecessors(func);
        for (index, block) in func.blocks.iter().enumerate() {
            let id = block_id(index);
            for (position, &op) in block.ops.iter().enumerate() {
                if let OpKind::StringUnitAt { string, .. } | OpKind::Length(string) =
                    func.values[op.0 as usize].kind
                    && func.values[string.0 as usize].ty == STRING
                {
                    from.entry(string).or_default().push((id, position + 1));
                }
            }
            let Terminator::Branch {
                cond,
                then_target,
                else_target,
                ..
            } = &block.terminator
            else {
                continue;
            };
            let Some((tested, null_on_true)) = null_test(func, *cond) else {
                continue;
            };
            let present = if null_on_true {
                *else_target
            } else {
                *then_target
            };
            // Only an edge that is the target's one way in: a merge reached
            // from elsewhere is not on the tested side.
            if then_target != else_target && incoming[present.0 as usize].len() == 1 {
                from.entry(tested).or_default().push((present, 0));
            }
        }
        Self { idom, from }
    }

    fn dominates(&self, over: BlockId, under: BlockId) -> bool {
        let mut at = Some(under);
        while let Some(block) = at {
            if block == over {
                return true;
            }
            at = self.idom[block.0 as usize];
        }
        false
    }

    /// Whether `value` is proven present before the op at `position` in `block`.
    pub(super) fn at(&self, _func: &Func, value: ValueId, block: BlockId, position: usize) -> bool {
        self.from.get(&value).is_some_and(|proofs| {
            proofs.iter().any(|&(proved, after)| {
                if proved == block {
                    after <= position
                } else {
                    self.dominates(proved, block)
                }
            })
        })
    }

    /// Whether `value` is proven present at the end of `block`.
    pub(super) fn at_end(&self, func: &Func, value: ValueId, block: BlockId) -> bool {
        self.at(func, value, block, usize::MAX)
    }
}

/// `value == null` (true on null) or `value != null` (false on null), for a
/// reference compared with a null or undefined constant.
pub(super) fn null_test(func: &Func, cond: ValueId) -> Option<(ValueId, bool)> {
    let OpKind::Binary { op, lhs, rhs } = func.values[cond.0 as usize].kind else {
        return None;
    };
    let null_on_true = match op {
        BinOp::Eq => true,
        BinOp::Ne => false,
        _ => return None,
    };
    let absence = |value: ValueId| {
        matches!(
            func.values[value.0 as usize].kind,
            OpKind::ConstNull | OpKind::ConstUndefined
        )
    };
    let tested = if absence(rhs) {
        lhs
    } else if absence(lhs) {
        rhs
    } else {
        return None;
    };
    func.values[tested.0 as usize]
        .ty
        .is_managed()
        .then_some((tested, null_on_true))
}

/// Which string fields every allocation fills before its object can be
/// observed.
///
/// An object starts zeroed, and a field read before its first store reads
/// null. So a field's storage is held present only when every allocation of
/// every layout sharing it stores the field before the object is used any
/// other way: before it is passed anywhere, stored anywhere, or read from at
/// a field not yet stored. A constructor called on the fresh object counts
/// as its stores before it lets the object out (`ready` below); after it, or
/// at the first other use, the scan stops, and what it has not seen stored
/// is unfilled. An object any other operation answers -- a runtime helper's,
/// a native call's, an unerasure's -- fills nothing this can see, unless the
/// operation only reads or passes back an object the program made: a
/// parameter, a field or element read, a global, a call into the program.
struct Ready<'p> {
    bodies: &'p [&'p Func],
    by_name: FxHashMap<&'p str, usize>,
    constructors: FxHashMap<usize, (FxHashSet<u32>, bool)>,
}

impl<'p> Ready<'p> {
    fn unfilled(
        program: &Program,
        bodies: &'p [&'p Func],
        storage: &StorageGroups<'_>,
    ) -> FxHashSet<usize> {
        let mut ready = Self {
            bodies,
            by_name: bodies
                .iter()
                .enumerate()
                .map(|(at, func)| (func.name.as_str(), at))
                .collect(),
            constructors: FxHashMap::default(),
        };
        let mut unfilled = FxHashSet::default();
        for func in bodies {
            for (index, block) in func.blocks.iter().enumerate() {
                for (position, &op) in block.ops.iter().enumerate() {
                    let value = &func.values[op.0 as usize];
                    let made = match &value.kind {
                        OpKind::ObjectNew { .. } => {
                            Some(ready.allocation(func, index, position, op))
                        }
                        // An object the program already holds, read or
                        // passed back: made by an allocation scanned here.
                        OpKind::Param(_)
                        | OpKind::FieldGet { .. }
                        | OpKind::OpenFieldGet { .. }
                        | OpKind::SharedFieldGet { .. }
                        | OpKind::GlobalGet(_)
                        | OpKind::ArrayGet { .. }
                        | OpKind::Call {
                            callee:
                                Callee::Direct(_) | Callee::Virtual { .. } | Callee::Closure { .. },
                            ..
                        } => None,
                        // Anything else that answers an object -- a runtime
                        // helper, a native call, an operation this list does
                        // not name -- fills nothing this can see.
                        _ => Some(FxHashSet::default()),
                    };
                    let (Some(stored), Some(layout)) = (made, storage.layouts.of(&value.ty)) else {
                        continue;
                    };
                    for (field, slot) in (0..).zip(&program.layouts[layout].fields) {
                        if slot.ty == STRING && !stored.contains(&field) {
                            unfilled.extend(storage.of(layout, field));
                        }
                    }
                }
            }
        }
        unfilled
    }

    /// The fields an allocation at `position` of block `index` stores before
    /// its object is used another way, in its own block.
    fn allocation(
        &mut self,
        func: &Func,
        index: usize,
        position: usize,
        object: ValueId,
    ) -> FxHashSet<u32> {
        let mut stored = FxHashSet::default();
        let ops = &func.blocks[index].ops[position + 1..];
        let _ = self.scan(func, ops, object, &mut stored);
        stored
    }

    /// Follow `object` through `ops`, adding what it stores. Whether the
    /// object was let out before the ops ended.
    fn scan(
        &mut self,
        func: &Func,
        ops: &[ValueId],
        object: ValueId,
        stored: &mut FxHashSet<u32>,
    ) -> bool {
        for &op in ops {
            let kind = &func.values[op.0 as usize].kind;
            let uses = super::verify::operands(kind);
            if !uses.contains(&object) {
                continue;
            }
            match kind {
                OpKind::FieldSet {
                    object: into,
                    field,
                    value,
                } if *into == object && *value != object => {
                    stored.insert(*field);
                }
                OpKind::FieldGet {
                    object: from,
                    field,
                } if *from == object && stored.contains(field) => {}
                OpKind::Retain(_) | OpKind::Release(_) => {}
                OpKind::Call {
                    callee: Callee::Direct(name),
                    args,
                    ..
                } if args.first() == Some(&object) && !args[1..].contains(&object) => {
                    let Some(&callee) = self.by_name.get(name.as_str()) else {
                        return true;
                    };
                    if !self.bodies[callee].initializes_receiver {
                        return true;
                    }
                    let (filled, escaped) = self.constructor(callee);
                    stored.extend(filled);
                    if escaped {
                        return true;
                    }
                }
                _ => return true,
            }
        }
        false
    }

    /// What a constructor stores on its receiver before letting it out, and
    /// whether it lets it out. Straight-line from its entry, through jumps to
    /// blocks with one way in; a branch ends what it can say.
    fn constructor(&mut self, at: usize) -> (FxHashSet<u32>, bool) {
        if let Some(known) = self.constructors.get(&at) {
            return known.clone();
        }
        // A constructor that reaches itself on its own receiver is not
        // straight-line; answer for it as letting the object out.
        self.constructors.insert(at, (FxHashSet::default(), true));
        let func = self.bodies[at];
        let receiver = func
            .blocks
            .iter()
            .flat_map(|block| &block.ops)
            .copied()
            .find(|op| matches!(func.values[op.0 as usize].kind, OpKind::Param(0)));
        let mut stored = FxHashSet::default();
        let escaped = match receiver {
            None => true,
            Some(receiver) => {
                let incoming = super::loops::predecessors(func);
                let mut block = 0usize;
                let mut seen = FxHashSet::default();
                loop {
                    if !seen.insert(block) {
                        break true;
                    }
                    let ops = &func.blocks[block].ops;
                    if self.scan(func, ops, receiver, &mut stored) {
                        break true;
                    }
                    match &func.blocks[block].terminator {
                        Terminator::Return(value) => break *value == Some(receiver),
                        Terminator::Jump { target, args }
                            if !args.contains(&receiver)
                                && incoming[target.0 as usize].len() == 1 =>
                        {
                            block = target.0 as usize;
                        }
                        _ => break true,
                    }
                }
            }
        };
        self.constructors.insert(at, (stored.clone(), escaped));
        (stored, escaped)
    }
}
