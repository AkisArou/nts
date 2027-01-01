//! A record entry that is known to be there is read without asking, and so is
//! a field that is known to be written.
//!
//! `rec[k]` of a `Record<string, Cell>` may be `undefined`, so a member read of
//! it tests its pointer (`lower/missing_entries`). Three things a program
//! writes already answer that test, and this pass folds it where one did:
//!
//! 1. `rec[k] = made`, or a test of `rec[k]` itself: the entry is not absent;
//! 2. `k in rec` or `Object.hasOwn(rec, k)` on its true edge: the key exists;
//! 3. `for (const k of Object.keys(rec))`, and `for`-`in`: the key exists.
//!
//! **A key that exists is not yet a value that does.** `rec.a = rec.missing`
//! writes the key `a` with the absent value. So 2 and 3 count only where
//! no table of the program can hold an absent reference ([`only_present`]):
//! every store's value is a proved reference, and every table is one this
//! program made and filled.
//!
//! **A field that may be unset** ([`Program::unset_references`]) is asked the
//! same way until the program has written it, and `h.t = made` or a test of
//! `h.t` says it has. Where every store of the program to a field of that name
//! is of a proved reference, a written one stays written ([`Unset`]), so no
//! call and no other store ends what is known of it.
//!
//! What is known is a forward flow over the function's blocks ([`State`]): a
//! fact holds where it holds on every way in, and ends at anything that could
//! remove an entry, write a table, or give a name a new value. Operands are
//! compared as the program names them ([`Term`]), so two reads of
//! `this.cells` are one table while nothing writes a field between them.

use std::collections::{BTreeMap, BTreeSet};

use nts_semantic_schema::{PropertyKey, TypeId};
use rustc_hash::{FxHashMap, FxHashSet};

use super::reachable::Roots;
use super::reference_presence::{Guards, MAKES_A_STRING, null_test};
use super::runtime::{self, MemoryEffect};
use super::{
    BlockId, Callee, Func, HirType, ManagedType, OpKind, Program, Terminator, UnOp, ValueId,
};

const GET: &str = "nts_map_get";
const HAS: &str = "nts_map_has";
const SET: &str = "nts_map_set";
const KEYS: &str = "nts_map_keys_str";

/// The calls whose container is empty, or filled from the program's own.
const MAKES_A_CONTAINER: &[&str] = &[
    "nts_map_new",
    "nts_map_new_f64",
    "nts_table_new",
    "nts_table_new_null_proto",
    "nts_map_copy",
    "nts_map_extend",
];

/// What an operand names while nothing it was read from is written.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Term {
    Value(u32),
    Text(String),
    Global(u32),
    Field(Box<Term>, u32, Slot),
}

/// What a field holds, as far as a store of one kind of value cannot be a
/// store of another kind.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Slot {
    Scalar,
    Text,
    Table,
    Array,
    Object,
    Any,
}

impl Slot {
    fn of(ty: &HirType) -> Self {
        match ty {
            HirType::Managed(ManagedType::String) => Self::Text,
            HirType::Managed(ManagedType::Table(..)) => Self::Table,
            HirType::Managed(ManagedType::Array(_)) => Self::Array,
            HirType::Managed(ManagedType::Object(_)) => Self::Object,
            ty if ty.is_scalar() => Self::Scalar,
            _ => Self::Any,
        }
    }

    fn may_be(self, other: Self) -> bool {
        self == other || self == Self::Any || other == Self::Any
    }
}

impl Term {
    fn any(&self, test: &impl Fn(&Self) -> bool) -> bool {
        test(self) || matches!(self, Self::Field(object, ..) if object.any(test))
    }
}

/// One entry of one table.
type Entry = (Term, Term);

/// What holds at one point of a function.
#[derive(Clone, Default, PartialEq, Eq)]
struct State {
    /// What the value of a field or global read still names.
    names: BTreeMap<u32, Term>,
    /// The key is in the table.
    exists: BTreeSet<Entry>,
    /// The entry is a reference.
    present: BTreeSet<Entry>,
    /// The entry a `get` or a `has` asked about, while its answer stands.
    asked: BTreeMap<u32, Entry>,
    /// The table an array of keys was read from.
    keys: BTreeMap<Term, Term>,
    /// The field holds a reference, and whether it does from here on.
    written: BTreeMap<Term, bool>,
}

impl State {
    /// Drop everything that mentions a term `gone` picks.
    fn forget(&mut self, gone: impl Fn(&Term) -> bool) {
        let kept = |entry: &Entry| !entry.0.any(&gone) && !entry.1.any(&gone);
        self.names.retain(|_, term| !term.any(&gone));
        self.exists.retain(kept);
        self.present.retain(kept);
        self.asked.retain(|_, entry| kept(entry));
        self.keys
            .retain(|array, table| !array.any(&gone) && !table.any(&gone));
        self.written.retain(|field, stays| match field {
            Term::Field(object, ..) if *stays => !object.any(&gone),
            _ => !field.any(&gone),
        });
    }

    /// Anything the program holds may have been written.
    fn forget_all(&mut self) {
        let mut written = std::mem::take(&mut self.written);
        written.retain(|field, stays| {
            *stays && matches!(field, Term::Field(object, ..) if matches!(**object, Term::Value(_)))
        });
        *self = Self {
            written,
            ..Self::default()
        };
    }

    /// `value` is defined again: a loop's next turn gives it another value.
    fn define(&mut self, value: ValueId) {
        self.names.remove(&value.0);
        self.asked.remove(&value.0);
        self.forget(|term| *term == Term::Value(value.0));
    }

    fn meet(&mut self, other: &Self) {
        self.names
            .retain(|at, term| other.names.get(at) == Some(term));
        self.exists.retain(|entry| other.exists.contains(entry));
        self.present.retain(|entry| other.present.contains(entry));
        self.asked
            .retain(|at, entry| other.asked.get(at) == Some(entry));
        self.keys
            .retain(|array, table| other.keys.get(array) == Some(table));
        self.written
            .retain(|field, stays| other.written.get(field) == Some(stays));
    }
}

/// The fields that may be unset, by each object type that has them, and
/// whether one stays written.
struct Unset(FxHashMap<(TypeId, u32), bool>);

impl Unset {
    fn of(program: &Program) -> Self {
        if program.unset_references.is_empty() {
            return Self(FxHashMap::default());
        }
        let fields = |layout: &super::Layout| {
            let types = layout.types.clone();
            layout
                .fields
                .iter()
                .enumerate()
                .filter_map(|(at, field)| Some((u32::try_from(at).ok()?, field.clone())))
                .flat_map(move |(at, field)| {
                    types
                        .clone()
                        .into_iter()
                        .map(move |ty| ((ty, at), field.clone()))
                })
                .collect::<Vec<_>>()
        };
        let all: FxHashMap<(TypeId, u32), super::Field> =
            program.layouts.iter().flat_map(fields).collect();
        // By name: one object can be written at a type that is not its own.
        let mut stays: FxHashSet<&PropertyKey> = program
            .unset_references
            .iter()
            .map(|(_, name)| name)
            .collect();
        for func in &program.funcs {
            let values = References::of(func);
            let guards = Guards::of(func);
            for (block, body) in func.blocks.iter().enumerate() {
                let block = BlockId(u32::try_from(block).unwrap_or(u32::MAX));
                for (position, &op) in body.ops.iter().enumerate() {
                    match func.value(op).kind {
                        OpKind::FieldSet {
                            object,
                            field,
                            value,
                        } if !values.present(func, value)
                            && !guards.at(func, through_erasure(func, value), block, position) =>
                        {
                            match object_type(func, object).and_then(|ty| all.get(&(ty, field))) {
                                Some(field) => {
                                    stays.remove(&field.name);
                                }
                                None => stays.clear(),
                            }
                        }
                        OpKind::OpenFieldSet { .. } => stays.clear(),
                        _ => {}
                    }
                }
            }
        }
        Self(
            all.iter()
                .filter(|(_, field)| {
                    field.declared_by.is_some_and(|class| {
                        program
                            .unset_references
                            .contains(&(class, field.name.clone()))
                    })
                })
                .map(|(at, field)| (*at, stays.contains(&field.name)))
                .collect(),
        )
    }

    /// Whether the field of `object` stays written once it is, where it may
    /// be unset at all.
    fn stays(&self, func: &Func, object: ValueId, field: u32) -> Option<bool> {
        if self.0.is_empty() {
            return None;
        }
        self.0.get(&(object_type(func, object)?, field)).copied()
    }

    fn read(&self, func: &Func, value: ValueId) -> bool {
        matches!(func.value(value).kind, OpKind::FieldGet { object, field }
            if self.stays(func, object, field).is_some())
    }
}

fn object_type(func: &Func, object: ValueId) -> Option<TypeId> {
    match func.value(object).ty {
        HirType::Managed(ManagedType::Object(ty)) => Some(ty),
        _ => None,
    }
}

/// Fold the tests this pass proves, returning how many.
pub(super) fn fold(program: &mut Program, roots: Roots<'_>) -> usize {
    let unset = Unset::of(program);
    let asking: Vec<usize> = (0..program.funcs.len())
        .filter(|&at| asks_a_claim(&program.funcs[at], &unset))
        .collect();
    if asking.is_empty() {
        return 0;
    }
    let full = only_present(program, roots);
    let foreign_counts = super::own::holds_foreign_counts(program);
    let mut folded = 0;
    for at in asking {
        let answers = Flow::of(&program.funcs[at], &unset, full, foreign_counts).answers();
        folded += answers.len();
        for (test, answer) in answers {
            program.funcs[at].values[test.0 as usize].kind = OpKind::ConstBool(answer);
        }
    }
    folded
}

/// Whether `func` tests a reference it read out of a string-keyed table, or of
/// a field that may be unset.
fn asks_a_claim(func: &Func, unset: &Unset) -> bool {
    func.values.iter().enumerate().any(|(at, _)| {
        u32::try_from(at)
            .ok()
            .and_then(|at| null_test(&func.values, ValueId(at)))
            .is_some_and(|(tested, _)| claimed_read(func, unset, tested).is_some())
    })
}

/// The read `value` was taken from: a `get`, or `value` itself where it is a
/// field's.
fn claimed_read(func: &Func, unset: &Unset, value: ValueId) -> Option<ValueId> {
    if unset.read(func, value) {
        return Some(value);
    }
    entry_read(func, value)
}

/// The `get` behind a reference read out of a string-keyed table.
fn entry_read(func: &Func, value: ValueId) -> Option<ValueId> {
    let OpKind::Unerase { value: read, .. } = func.value(value).kind else {
        return None;
    };
    let (GET, [table, ..]) = external(func, read)? else {
        return None;
    };
    is_table(&func.value(*table).ty).then_some(read)
}

fn is_table(ty: &HirType) -> bool {
    matches!(ty, HirType::Managed(ManagedType::Table(key, _))
        if **key == HirType::Managed(ManagedType::String))
}

fn external(func: &Func, op: ValueId) -> Option<(&str, &[ValueId])> {
    match &func.value(op).kind {
        OpKind::Call {
            callee: Callee::External(name),
            args,
            ..
        } => Some((name.as_str(), args.as_slice())),
        _ => None,
    }
}

/// Whether no table of the program can hold an absent reference.
///
/// Every store any function makes, into any keyed container, must be of a
/// number, a boolean or a proved reference, whatever the container's type:
/// one table can be seen at two. And every container must be this program's:
/// one a host, a parser or an outside caller hands over was filled by stores
/// nothing here can see.
fn only_present(program: &Program, roots: Roots<'_>) -> bool {
    // The runtime fills no table of its own, so what it calls back with is the
    // program's: only a caller outside the program can bring another one in.
    let outward: FxHashSet<&str> = super::reachable::root_names(program, roots)
        .into_iter()
        .collect();
    program.funcs.iter().all(|func| {
        let takes = |ty: &HirType| ty.is_managed() && *ty != HirType::Managed(ManagedType::String);
        if outward.contains(func.name.as_str())
            && func
                .params
                .iter()
                .any(|param| takes(&param.ty) || param.ty == HirType::Erased)
        {
            return false;
        }
        let guards = Guards::of(func);
        let values = References::of(func);
        func.blocks.iter().enumerate().all(|(block, body)| {
            let block = BlockId(u32::try_from(block).unwrap_or(u32::MAX));
            body.ops.iter().enumerate().all(|(position, &op)| {
                if let Some((name, args)) = external(func, op)
                    && name.starts_with("nts_map_")
                {
                    let stored = match (name, args) {
                        (SET, [_, _, value, _]) => *value,
                        // Reads, removals, and tables filled from tables.
                        _ => return true,
                    };
                    return values.present(func, stored)
                        || guards.at(func, through_erasure(func, stored), block, position);
                }
                keeps_tables_known(func, op)
            })
        })
    })
}

/// Whether `op` brings in no container that something else filled. What makes
/// one is a call out of the program; every other value is one it was given.
fn keeps_tables_known(func: &Func, op: ValueId) -> bool {
    let value = func.value(op);
    if !matches!(
        value.ty,
        HirType::Managed(ManagedType::Table(..) | ManagedType::Map(..))
    ) {
        return true;
    }
    match &value.kind {
        OpKind::Call {
            callee: Callee::External(name),
            ..
        } => MAKES_A_CONTAINER.contains(&name.as_str()),
        OpKind::Call {
            callee: Callee::Native(_),
            ..
        } => false,
        _ => true,
    }
}

/// The value an erasure holds.
fn through_erasure(func: &Func, value: ValueId) -> ValueId {
    match func.value(value).kind {
        OpKind::Erase { value, .. } => value,
        _ => value,
    }
}

/// The values of one function that are references by how they are made, or no
/// references at all. Block parameters by an optimistic fixpoint.
struct References(FxHashSet<ValueId>);

impl References {
    fn of(func: &Func) -> Self {
        let incoming = super::loops::predecessors(func);
        let mut merges = Vec::new();
        for (block, sources) in func.blocks.iter().zip(&incoming) {
            for (slot, &param) in block.params.iter().enumerate() {
                if func.value(param).ty.is_managed() && !sources.is_empty() {
                    merges.push((param, slot, sources));
                }
            }
        }
        let mut found = Self(merges.iter().map(|&(param, ..)| param).collect());
        loop {
            let before = found.0.len();
            for &(param, slot, sources) in &merges {
                let fed = sources
                    .iter()
                    .all(|(_, args)| args.get(slot).is_some_and(|&arg| found.present(func, arg)));
                if !fed {
                    found.0.remove(&param);
                }
            }
            if found.0.len() == before {
                return found;
            }
        }
    }

    fn present(&self, func: &Func, value: ValueId) -> bool {
        let op = func.value(value);
        if op.ty.is_scalar() {
            return true;
        }
        match &op.kind {
            OpKind::Erase { value, .. } | OpKind::Convert(value) => self.present(func, *value),
            OpKind::ObjectNew { .. }
            | OpKind::ArrayNew { .. }
            | OpKind::ConstString(_)
            | OpKind::ConstTemplate { .. }
            | OpKind::ConcatParts(_)
            | OpKind::Binary { .. } => true,
            OpKind::Call {
                callee: Callee::External(name),
                ..
            } => {
                MAKES_A_STRING.contains(&name.as_str())
                    || matches!(
                        runtime::memory_effect(name),
                        Some(MemoryEffect::FreshAllocation)
                    )
            }
            _ => self.0.contains(&value),
        }
    }
}

struct Flow<'f> {
    func: &'f Func,
    unset: &'f Unset,
    /// The values a table or key operand is read through.
    relevant: FxHashSet<ValueId>,
    references: References,
    guards: Guards,
    full: bool,
    foreign_counts: bool,
}

impl<'f> Flow<'f> {
    fn of(func: &'f Func, unset: &'f Unset, full: bool, foreign_counts: bool) -> Self {
        let mut pending: Vec<ValueId> = func
            .blocks
            .iter()
            .flat_map(|block| &block.ops)
            .filter_map(|&op| match external(func, op)? {
                (GET | HAS | SET, [table, key, ..]) => Some(vec![*table, *key]),
                (KEYS, [table, ..]) => Some(vec![*table, op]),
                _ => None,
            })
            .flatten()
            .collect();
        for &op in func.blocks.iter().flat_map(|block| &block.ops) {
            match func.value(op).kind {
                OpKind::FieldGet { object, field }
                    if unset.stays(func, object, field).is_some() =>
                {
                    pending.push(op);
                }
                OpKind::FieldSet { object, field, .. }
                    if unset.stays(func, object, field).is_some() =>
                {
                    pending.push(object);
                }
                _ => {}
            }
        }
        let mut relevant = FxHashSet::default();
        while let Some(at) = pending.pop() {
            if relevant.insert(at) {
                match func.value(at).kind {
                    OpKind::Erase { value, .. } => pending.push(value),
                    OpKind::FieldGet { object, .. } => pending.push(object),
                    OpKind::ArrayGet { array, .. } => pending.push(array),
                    _ => {}
                }
            }
        }
        Self {
            func,
            unset,
            relevant,
            references: References::of(func),
            guards: Guards::of(func),
            full,
            foreign_counts,
        }
    }

    /// The tests a known entry answers, with the answer.
    fn answers(&self) -> Vec<(ValueId, bool)> {
        let entries = self.entries();
        let mut known = FxHashSet::default();
        for (state, block) in entries.into_iter().zip(&self.func.blocks) {
            let Some(mut state) = state else { continue };
            for (position, &op) in block.ops.iter().enumerate() {
                if let Some((GET, [table, key, _])) = external(self.func, op) {
                    let entry = (self.term(&state, *table), self.term(&state, *key));
                    if state.present.contains(&entry) || self.full && state.exists.contains(&entry)
                    {
                        known.insert(op);
                    }
                }
                if let Some((field, _)) = self.unset_field(&state, op)
                    && state.written.contains_key(&field)
                {
                    known.insert(op);
                }
                self.step(&mut state, op, position);
            }
        }
        if known.is_empty() {
            return Vec::new();
        }
        self.func
            .blocks
            .iter()
            .flat_map(|block| &block.ops)
            .filter_map(|&op| {
                let (tested, absent_on_true) = null_test(&self.func.values, op)?;
                let read = claimed_read(self.func, self.unset, tested)?;
                known.contains(&read).then_some((op, !absent_on_true))
            })
            .collect()
    }

    /// What holds on entry to each block; `None` for one nothing reaches.
    fn entries(&self) -> Vec<Option<State>> {
        let mut entries: Vec<Option<State>> = vec![None; self.func.blocks.len()];
        entries[0] = Some(State::default());
        let mut pending = BTreeSet::from([0_usize]);
        while let Some(at) = pending.pop_first() {
            let Some(mut state) = entries[at].clone() else {
                continue;
            };
            let block = &self.func.blocks[at];
            for (position, &op) in block.ops.iter().enumerate() {
                self.step(&mut state, op, position);
            }
            for (target, state) in self.leaving(&block.terminator, &state) {
                let target = target.0 as usize;
                let mut state = state;
                for &param in &self.func.blocks[target].params {
                    state.define(param);
                }
                let merged = match &entries[target] {
                    Some(held) => {
                        state.meet(held);
                        if state == *held {
                            continue;
                        }
                        state
                    }
                    None => state,
                };
                entries[target] = Some(merged);
                pending.insert(target);
            }
        }
        entries
    }

    /// The state each edge out of a block carries.
    fn leaving(&self, terminator: &Terminator, state: &State) -> Vec<(BlockId, State)> {
        match terminator {
            Terminator::Jump { target, .. } => vec![(*target, state.clone())],
            Terminator::Branch {
                cond,
                then_target,
                else_target,
                ..
            } => {
                let mut edges = [state.clone(), state.clone()];
                if let Some((asked, on_true, reference)) = self.question(*cond) {
                    let holds = &mut edges[usize::from(!on_true)];
                    if let Some(entry) = state.asked.get(&asked.0) {
                        holds.exists.insert(entry.clone());
                        if reference {
                            holds.present.insert(entry.clone());
                        }
                    }
                    if let OpKind::FieldGet { object, field } = self.func.value(asked).kind
                        && let Some(stays) = self.unset.stays(self.func, object, field)
                        && let Some(field) = state.names.get(&asked.0)
                    {
                        holds.written.insert(field.clone(), stays);
                    }
                }
                let [then, other] = edges;
                vec![(*then_target, then), (*else_target, other)]
            }
            Terminator::Return(_) | Terminator::Unreachable | Terminator::FellThrough => Vec::new(),
        }
    }

    /// The lookup or the field's read `cond` is the answer of, whether true
    /// says the entry is there, and whether it then is a reference.
    fn question(&self, cond: ValueId) -> Option<(ValueId, bool, bool)> {
        let mut at = cond;
        let mut on_true = true;
        // Bounded by the function: a chain of copies visits a value once.
        for _ in 0..self.func.values.len() {
            if let Some((tested, absent_on_true)) = null_test(&self.func.values, at) {
                let read = claimed_read(self.func, self.unset, tested)?;
                return Some((read, on_true != absent_on_true, true));
            }
            at = match &self.func.value(at).kind {
                // Only a reference is truthy; an empty string is one too.
                OpKind::Unary {
                    op: UnOp::Truthy,
                    operand,
                } => {
                    let read = claimed_read(self.func, self.unset, *operand)?;
                    return on_true.then_some((read, true, true));
                }
                OpKind::Unary {
                    op: UnOp::Not,
                    operand,
                } => {
                    on_true = !on_true;
                    *operand
                }
                OpKind::BlockParam(_) => self.one_source(at)?,
                _ => {
                    let (HAS, _) = external(self.func, at)? else {
                        return None;
                    };
                    return Some((at, on_true, false));
                }
            };
        }
        None
    }

    /// The one value every edge gives a block parameter.
    fn one_source(&self, param: ValueId) -> Option<ValueId> {
        let (block, slot) = self
            .func
            .blocks
            .iter()
            .enumerate()
            .find_map(|(at, block)| {
                Some((at, block.params.iter().position(|&held| held == param)?))
            })?;
        let mut sources = super::loops::predecessors(self.func)
            .swap_remove(block)
            .into_iter()
            .map(|(_, args)| args.get(slot).copied());
        let first = sources.next()??;
        sources.all(|source| source == Some(first)).then_some(first)
    }

    fn term(&self, state: &State, value: ValueId) -> Term {
        match &self.func.value(value).kind {
            OpKind::Erase { value, .. } => self.term(state, *value),
            OpKind::ConstString(text) => Term::Text(format!("{text:?}")),
            _ => state
                .names
                .get(&value.0)
                .cloned()
                .unwrap_or(Term::Value(value.0)),
        }
    }

    /// The field `op` reads or writes, by name, where it is one that may be
    /// unset, and whether it stays written.
    fn unset_field(&self, state: &State, op: ValueId) -> Option<(Term, bool)> {
        let (object, field, held) = match self.func.value(op).kind {
            OpKind::FieldGet { object, field } => (object, field, op),
            OpKind::FieldSet {
                object,
                field,
                value,
            } => (object, field, value),
            _ => return None,
        };
        let stays = self.unset.stays(self.func, object, field)?;
        let slot = Slot::of(&self.func.value(held).ty);
        let object = Box::new(self.term(state, object));
        Some((Term::Field(object, field, slot), stays))
    }

    /// What `op` changes.
    fn step(&self, state: &mut State, op: ValueId, position: usize) {
        if let Some((name, args)) = external(self.func, op) {
            state.define(op);
            self.call(state, op, name, args, position);
            return;
        }
        let kind = &self.func.value(op).kind;
        if self.relevant.contains(&op) || !matches!(kind, OpKind::FieldGet { .. }) {
            state.define(op);
        }
        match kind {
            OpKind::GlobalGet(global) if self.relevant.contains(&op) => {
                state.names.insert(op.0, Term::Global(*global));
            }
            OpKind::FieldGet { object, field } if self.relevant.contains(&op) => {
                let object = self.term(state, *object);
                let slot = Slot::of(&self.func.value(op).ty);
                state
                    .names
                    .insert(op.0, Term::Field(Box::new(object), *field, slot));
            }
            // Stopping out of range writes nothing, and nothing runs after it.
            OpKind::ArrayGet { array, .. } => {
                let array = self.term(state, *array);
                if let Some(table) = state.keys.get(&array).cloned() {
                    state.exists.insert((table, Term::Value(op.0)));
                }
            }
            OpKind::GlobalSet { global, .. } => {
                state.forget(|term| *term == Term::Global(*global));
            }
            OpKind::FieldSet { value, .. } => {
                let stored = Slot::of(&self.func.value(*value).ty);
                let written = self.unset_field(state, op).filter(|_| {
                    self.references.present(self.func, *value) || self.guarded(op, *value, position)
                });
                state.forget(|term| matches!(term, Term::Field(_, _, slot) if slot.may_be(stored)));
                // The object may be named by a field of the kind written.
                if let Some((field, stays)) = written
                    && let Term::Field(object, ..) = &field
                    && !object
                        .any(&|term| matches!(term, Term::Field(_, _, slot) if slot.may_be(stored)))
                {
                    state.written.insert(field, stays);
                }
            }
            OpKind::OpenFieldSet { .. } => {
                state.forget(|term| matches!(term, Term::Field(..)));
            }
            OpKind::ArraySet { .. } => state.keys.clear(),
            OpKind::Await { .. } | OpKind::Yield { .. } | OpKind::Suspend { .. } => {
                state.forget_all();
            }
            _ if super::dce::has_effects(self.func.value(op)) => state.forget_all(),
            _ => {}
        }
    }

    fn call(&self, state: &mut State, op: ValueId, name: &str, args: &[ValueId], position: usize) {
        match (name, args) {
            (GET | HAS, [table, key, _]) if !self.foreign_counts => {
                let entry = (self.term(state, *table), self.term(state, *key));
                state.asked.insert(op.0, entry);
            }
            (KEYS, [table]) => {
                let table = self.term(state, *table);
                state.keys.insert(Term::Value(op.0), table);
            }
            (SET, [table, key, value, _]) if !self.foreign_counts => {
                let entry = (self.term(state, *table), self.term(state, *key));
                // An earlier `get` keeps the answer it read, and says nothing
                // of the entry any more.
                state.asked.clear();
                if self.references.present(self.func, *value) || self.guarded(op, *value, position)
                {
                    state.present.insert(entry.clone());
                } else {
                    // The same entry may go by another name.
                    state.present.clear();
                }
                state.exists.insert(entry);
            }
            _ if runtime::reads_only(name)
                || matches!(
                    runtime::memory_effect(name),
                    Some(
                        MemoryEffect::ScalarRead
                            | MemoryEffect::FreshAllocation
                            | MemoryEffect::StringResult
                            | MemoryEffect::StringFacts
                    )
                ) => {}
            _ => state.forget_all(),
        }
    }

    fn guarded(&self, op: ValueId, stored: ValueId, position: usize) -> bool {
        let Some(block) = self
            .func
            .blocks
            .iter()
            .position(|block| block.ops.get(position) == Some(&op))
        else {
            return false;
        };
        let block = BlockId(u32::try_from(block).unwrap_or(u32::MAX));
        self.guards.at(
            self.func,
            through_erasure(self.func, stored),
            block,
            position,
        )
    }
}
