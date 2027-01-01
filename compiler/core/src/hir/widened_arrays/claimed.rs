//! Arrays an `unknown` carries from an `any[]` to a reader that names a kind
//! of element: `const e: any = [2, 3]; sum(e as number[])`.
//!
//! No view marks the two names, since the value between them has no type, so
//! [`erased_arrays::Flow`] says which reads each array reaches. The array and
//! its reader then agree in one of two ways, and a pair that can do neither is
//! left for `erased_arrays::decide`, which has the read stop by name:
//!
//! - **The array is built as its reader's** ([`narrow`]). Everything stored in
//!   it is of the one kind its readers name, so its slots are too, and the
//!   reader runs at full speed. The `any[]` name reads a slot and erases it.
//! - **The reader takes it as tagged** ([`view`]), as a `number[]` with an
//!   `unknown[]` view does: what is read is a claim. Only where every array
//!   which can arrive is tagged and the program makes none under the reader's
//!   own name, so no array typed throughout pays for it.
//!
//! A reader of numbers or booleans which a tagged array reaches in any case
//! takes every one of them as tagged ([`together`]): one of each would be two
//! kinds of slot, and stop it.
//!
//! # An array of no kind yet
//!
//! One name may be all that is written of several arrays the program keeps
//! apart: `d["names"] = []` and `d["counts"] = []`, each filled through a cast of
//! its own. No one kind is every reader's, and an empty array is none either. So
//! where nothing is put in an `any[]` through its own name, an empty one is made
//! with no kind ([`leave_open`]), and the first write gives it one while the
//! program runs ([`unset`](super::unset)). Every name is held to that from then
//! on, and a name that only looks at an empty array changes nothing.
//!
//! # What keeps an array tagged
//!
//! A slot of numbers has no `undefined`, so an array is only built as `K[]`
//! where none can be missing: every element written is a `K`, through every name
//! the array has, and nothing makes a slot without writing one (`new Array(n)`,
//! a longer `length`, `fill()`). An element written past the end leaves the
//! ones between unwritten, so an `any[]` that may be written so keeps its tags,
//! whatever its readers want ([`gaps`]).
//!
//! A slot of references can be null, which means what its readers say it does:
//! `undefined` in a `(string | undefined)[]`, `null` in a `(string | null)[]`,
//! and nothing in a `string[]`. So an `undefined` stored through the `any[]`
//! name is a null slot of the first kind, and keeps the array tagged for the
//! other two. What a reader writes is only in question where the `any[]` name
//! reads an element, or anything reads the array by its descriptor: that asks
//! which absence a null slot is, and one a reader grew by a `length` is
//! `undefined` whatever its type says.

use std::collections::VecDeque;

use rustc_hash::{FxHashMap, FxHashSet};

use super::super::array_helpers::{self, ArrayOp, Slots};
use super::super::erased_arrays::{BUILT, BY_DESCRIPTOR, Flow, Set, null_slot};
use super::super::fields::LayoutIndex;
use super::super::{
    Absent, ArrayFill, Callee, Func, HirType, ManagedType, Op, OpKind, Program, ValueId, tags,
};
use super::{Classes, Place, UNSET, VALUES, VIEW, array_of_values, is_a_hole_mark, live};

/// Give each array read out of an erased value the slots its reader wants, or
/// its reader the array's, where one of the two can be.
pub(super) fn settle(program: &mut Program) {
    let named = |program: &Program, wanted: fn(&HirType) -> bool| {
        program
            .funcs
            .iter()
            .flat_map(live)
            .filter_map(|(_, op)| claim(op))
            .any(|(_, element)| wanted(element) && program.claimed_arrays.cover(element))
    };
    let built = |program: &Program| {
        program.funcs.iter().any(|func| {
            live(func).any(|(_, op)| {
                matches!(op.kind, OpKind::Erase { value, .. }
                    if func.value(value).ty == array_of_values())
            })
        })
    };
    if !named(program, |element| *element != VALUES) || !built(program) {
        return;
    }
    narrow(program);
    if named(program, viewed) {
        view(program);
    }
}

/// The value an operation reads an array out of, and the element type it names.
fn claim(op: &Op) -> Option<(ValueId, &HirType)> {
    match op.kind {
        OpKind::Unerase { value, .. } => match &op.ty {
            HirType::Managed(ManagedType::Array(element)) => Some((value, element)),
            _ => None,
        },
        _ => None,
    }
}

/// Whether a tagged array can be read as one of `element` by claims.
fn viewed(element: &HirType) -> bool {
    super::viewable(&VALUES, element)
}

/// What the program does to the arrays of one class of `any[]`.
#[derive(Default)]
struct Tagged {
    /// The types stored, and which absences beside them.
    stored: FxHashSet<HirType>,
    absences: FxHashSet<Absent>,
    /// The array types its readers may name.
    readers: Set,
    /// An element is read through the `any[]` name.
    read: bool,
    /// Something keeps the slots tagged.
    kept: bool,
    /// An empty one is made.
    empty: bool,
}

impl Tagged {
    /// Whether an empty one may be made with no kind, for readers of `wanted`.
    /// One `held` inside something shares its class with every other that is, so
    /// what fills some of them says nothing of the rest.
    fn may_have_none(&self, held: bool, wanted: &[&HirType]) -> bool {
        let filled = !self.stored.is_empty() || !self.absences.is_empty();
        self.empty
            && (held || !filled && !self.read && !self.kept)
            && wanted.iter().any(|&element| *element != VALUES)
    }
}

/// Build each `any[]` whose readers all name one other kind as that kind, and
/// each empty one no kind can be chosen for as none ([`leave_open`]).
fn narrow(program: &mut Program) {
    let mut flow = Flow::of(program);
    let readers = flow.readers(program);
    let mut classes = Classes::beside_erased(program);
    let mut tagged: FxHashMap<usize, Tagged> = FxHashMap::default();
    // The classes of arrays the readers name, and those which may come to hold
    // a slot that is absent: written so, or grown.
    let mut named: Vec<(HirType, usize)> = Vec::new();
    let mut absent: FxHashSet<usize> = FxHashSet::default();
    let mut grown: FxHashSet<usize> = FxHashSet::default();
    // Where each `any[]` is erased: its class, and the place it is put.
    let mut erasures: Vec<(usize, usize)> = Vec::new();
    for (index, func) in program.funcs.iter().enumerate() {
        for (id, op) in live(func) {
            if let OpKind::Erase { value, .. } = op.kind
                && let Some(root) = tagged_root(&mut classes, index, func, value)
            {
                let class = tagged.entry(root).or_default();
                class.readers |= readers[flow.value(index, id)];
                erasures.push((root, flow.value(index, id)));
            }
            if let Some((_, element)) = claim(op)
                && let Some(root) = classes.value(index, func, id)
            {
                named.push((element.clone(), root));
            }
            uses(&mut classes, index, func, id, &mut tagged);
            if let Some((array, how)) = may_be_absent(func, op)
                && let Some(root) = classes.value(index, func, array)
            {
                match how {
                    Missing::Written => absent.insert(root),
                    Missing::Grown => grown.insert(root),
                };
            }
        }
    }
    let held = classes
        .places
        .get(&Place::Held(VALUES))
        .copied()
        .map(|node| classes.root(node));
    let layouts = LayoutIndex::build(program);
    let mut chosen: FxHashMap<usize, Chosen> = FxHashMap::default();
    let mut open: FxHashSet<usize> = FxHashSet::default();
    for (root, class) in tagged {
        let of_root = &classes.of_root[root];
        if of_root.narrow || of_root.pinned.is_some() {
            continue;
        }
        let (wanted, all) = flow.kinds.of(class.readers);
        let held = held == Some(root);
        if class.may_have_none(held, &wanted) {
            open.insert(root);
        }
        if class.kept || held {
            continue;
        }
        let [wanted] = wanted.as_slice() else {
            continue;
        };
        let same = |stored: &HirType| {
            stored == *wanted
                || layouts
                    .of(stored)
                    .is_some_and(|at| layouts.of(wanted) == Some(at))
        };
        let seen = class.read || class.readers & BY_DESCRIPTOR != 0;
        let by_readers = |missing: &FxHashSet<usize>| {
            named
                .iter()
                .any(|(element, root)| element == *wanted && missing.contains(root))
        };
        let null = null_slot(class.readers);
        let absences = match null {
            Some(Absent::Undefined) => true,
            Some(Absent::Null) => !(seen && by_readers(&grown)),
            Some(Absent::Impossible) => !(seen && (by_readers(&absent) || by_readers(&grown))),
            None => !by_readers(&absent) && !by_readers(&grown),
        } && class.absences.iter().all(|&kind| null == Some(kind));
        if all
            && absences
            && **wanted != VALUES
            && Slots::of(wanted).is_some_and(|slots| slots != Slots::Foreign)
            && class.stored.iter().all(same)
        {
            let chose = Chosen {
                element: (*wanted).clone(),
                null: null == Some(Absent::Null),
            };
            chosen.insert(root, chose);
        }
    }
    gaps(program, &mut classes, &mut chosen);
    together(program, &mut flow, &mut classes, &mut chosen, &erasures);
    open.retain(|root| !chosen.contains_key(root));
    if !chosen.is_empty() {
        retype(program, &mut classes, &chosen);
    }
    if !open.is_empty() {
        leave_open(program, &mut classes, &open);
    }
}

/// Leave tagged each `any[]` of `chosen` that a store may leave a gap in.
fn gaps(program: &Program, classes: &mut Classes, chosen: &mut FxHashMap<usize, Chosen>) {
    if chosen.is_empty() {
        return;
    }
    for (index, func) in program.funcs.iter().enumerate() {
        let mut stores: FxHashMap<ValueId, usize> = FxHashMap::default();
        for (_, op) in live(func) {
            if let OpKind::ArraySet { array, .. } = op.kind
                && let Some(root) = tagged_root(classes, index, func, array)
                && chosen.contains_key(&root)
            {
                stores.insert(array, root);
            }
        }
        let roots: FxHashSet<usize> = stores.values().copied().collect();
        for root in roots {
            if super::gaps::may_leave_one(func, |array| stores.get(&array) == Some(&root)) {
                chosen.remove(&root);
            }
        }
    }
}

/// Whether `op` makes an empty array.
fn makes_an_empty(func: &Func, op: &Op) -> bool {
    matches!(op.kind, OpKind::ArrayNew { length, .. }
        if matches!(func.value(length).kind, OpKind::ConstFloat(0.0) | OpKind::ConstInt(0)))
}

/// Make each empty array of the classes `open` with no kind.
fn leave_open(program: &mut Program, classes: &mut Classes, open: &FxHashSet<usize>) {
    for (index, func) in program.funcs.iter_mut().enumerate() {
        for at in 0..func.values.len() {
            let id = ValueId(u32::try_from(at).expect("a function's values fit a u32"));
            if makes_an_empty(func, func.value(id))
                && tagged_root(classes, index, func, id).is_some_and(|root| open.contains(&root))
            {
                func.values[at].kind = OpKind::Call {
                    callee: Callee::External(UNSET.to_owned()),
                    args: Vec::new(),
                    frame: None,
                };
            }
        }
    }
}

fn tagged_root(classes: &mut Classes, index: usize, func: &Func, value: ValueId) -> Option<usize> {
    if func.value(value).ty != array_of_values() {
        return None;
    }
    classes.value(index, func, value)
}

/// What `value` is under its erasure, and which absence it may be instead.
fn stored(func: &Func, value: ValueId) -> Option<(Option<&HirType>, Absent)> {
    match func.value(value).kind {
        OpKind::Erase { value, absent, .. } => Some((Some(&func.value(value).ty), absent)),
        OpKind::ConstUndefined => Some((None, Absent::Undefined)),
        OpKind::ConstNull => Some((None, Absent::Null)),
        _ => None,
    }
}

/// Record what one operation asks of the `any[]`s it names.
fn uses(
    classes: &mut Classes,
    index: usize,
    func: &Func,
    id: ValueId,
    tagged: &mut FxHashMap<usize, Tagged>,
) {
    let op = func.value(id);
    if makes_an_empty(func, op)
        && let Some(root) = tagged_root(classes, index, func, id)
    {
        tagged.entry(root).or_default().empty = true;
    }
    let mut store = |classes: &mut Classes, array: ValueId, value: ValueId| {
        if let Some(root) = tagged_root(classes, index, func, array) {
            let class = tagged.entry(root).or_default();
            match stored(func, value) {
                Some((ty, absent)) => {
                    class.stored.extend(ty.cloned());
                    if absent != Absent::Impossible {
                        class.absences.insert(absent);
                    }
                }
                None => class.kept = true,
            }
        }
    };
    let kept: Vec<ValueId> = match &op.kind {
        OpKind::ArrayNew {
            fill: ArrayFill::Holes,
            length,
            ..
        } if !matches!(func.value(*length).kind, OpKind::ConstFloat(0.0)) => vec![id],
        OpKind::ArraySet { array, value, .. } => {
            store(classes, *array, *value);
            Vec::new()
        }
        OpKind::ArrayGet { array, .. } => {
            if let Some(root) = tagged_root(classes, index, func, *array) {
                tagged.entry(root).or_default().read = true;
            }
            Vec::new()
        }
        OpKind::Call {
            callee: Callee::External(name),
            args,
            ..
        } => match array_helpers::operation(name) {
            Some((ArrayOp::Push | ArrayOp::Unshift, _)) => {
                store(classes, args[0], args[1]);
                Vec::new()
            }
            _ if name == VIEW
                || is_a_hole_mark(name)
                || matches!(name.as_str(), "nts_array_join_any" | "nts_array_to_string") =>
            {
                Vec::new()
            }
            _ => args.iter().copied().chain([id]).collect(),
        },
        _ => Vec::new(),
    };
    for array in kept {
        if let Some(root) = tagged_root(classes, index, func, array) {
            tagged.entry(root).or_default().kept = true;
        }
    }
}

/// Leave tagged each `any[]` of `chosen` that reaches a reader of numbers or
/// booleans beside one which stays tagged, where that reader can take both by
/// claims.
fn together(
    program: &Program,
    flow: &mut Flow,
    classes: &mut Classes,
    chosen: &mut FxHashMap<usize, Chosen>,
    erasures: &[(usize, usize)],
) {
    if !chosen.values().any(|chose| viewed(&chose.element)) {
        return;
    }
    let Some(typed) = keep_their_slots(program, classes) else {
        return;
    };
    let mut readers: Vec<usize> = Vec::new();
    for (index, func) in program.funcs.iter().enumerate() {
        for (id, op) in live(func) {
            if let Some((value, element)) = claim(op)
                && viewed(element)
                && let Some(root) = classes.value(index, func, id)
                && !typed.contains(&root)
            {
                readers.push(flow.value(index, value));
            }
        }
    }
    let built: FxHashSet<usize> = erasures
        .iter()
        .filter(|(root, _)| chosen.contains_key(root))
        .map(|&(_, place)| place)
        .collect();
    let tagged = flow.kinds.bit(&VALUES);
    let mut arriving = flow.arrivals_with(program, &built);
    let mut reaches: Vec<Set> = vec![0; arriving.len()];
    loop {
        let both: VecDeque<usize> = readers
            .iter()
            .copied()
            .filter(|&at| arriving[at] == tagged | BUILT && reaches[at] == 0)
            .collect();
        if both.is_empty() {
            return;
        }
        for &reader in &both {
            reaches[reader] = BUILT;
        }
        flow.grow_from(&mut reaches, both, true);
        let mut left = FxHashSet::default();
        for &(root, place) in erasures {
            if reaches[place] != 0 && chosen.remove(&root).is_some() {
                left.insert(root);
            }
        }
        let mut now = VecDeque::new();
        for &(_, place) in erasures.iter().filter(|(root, _)| left.contains(root)) {
            arriving[place] |= tagged;
            now.push_back(place);
        }
        flow.grow_from(&mut arriving, now, false);
    }
}

/// The classes of arrays that keep the slots their own name says: one the
/// program makes under it, one held inside something, and one a host reads.
/// `None` where every class does.
fn keep_their_slots(program: &Program, classes: &mut Classes) -> Option<FxHashSet<usize>> {
    // The tagged arrays an erased value holds are one class to the views, so
    // one of them that something else reads at a width would refuse them all.
    if let Some(&node) = classes.places.get(&Place::Held(VALUES)) {
        let root = classes.root(node);
        if classes.of_root[root].fixed.is_some() {
            return None;
        }
    }
    let mut kept: FxHashSet<usize> = FxHashSet::default();
    for (index, func) in program.funcs.iter().enumerate() {
        for (id, op) in live(func) {
            if matches!(op.kind, OpKind::ArrayNew { .. }) {
                kept.extend(classes.value(index, func, id));
            }
        }
    }
    let held: Vec<usize> = classes
        .places
        .iter()
        .filter(|(place, _)| matches!(place, Place::Held(_)))
        .map(|(_, &node)| node)
        .collect();
    kept.extend(held.into_iter().map(|node| classes.root(node)));
    let fixed = classes.of_root.iter().enumerate();
    kept.extend(
        fixed
            .filter(|(_, class)| class.fixed.is_some())
            .map(|(root, _)| root),
    );
    Some(kept)
}

/// How a slot comes to hold nothing.
enum Missing {
    /// Null is written to it.
    Written,
    /// The array grew over it, and nothing was.
    Grown,
}

/// The typed array `op` may leave with a slot that is absent, and how.
fn may_be_absent(func: &Func, op: &Op) -> Option<(ValueId, Missing)> {
    let (array, written) = match &op.kind {
        OpKind::ArraySet { array, value, .. } => (*array, Some(*value)),
        OpKind::Call {
            callee: Callee::External(name),
            args,
            ..
        } => match array_helpers::operation(name)?.0 {
            ArrayOp::Push | ArrayOp::Unshift | ArrayOp::Fill => (args[0], Some(args[1])),
            ArrayOp::Open | ArrayOp::Extend | ArrayOp::SetLength => (args[0], None),
            _ => return None,
        },
        _ => return None,
    };
    let HirType::Managed(ManagedType::Array(element)) = &func.value(array).ty else {
        return None;
    };
    match written {
        None => Some((array, Missing::Grown)),
        Some(value) => (element.is_managed() && !never_absent(func, value, &mut Vec::new()))
            .then_some((array, Missing::Written)),
    }
}

/// Whether the reference `value` is one some operation here made.
fn never_absent(func: &Func, value: ValueId, passed: &mut Vec<ValueId>) -> bool {
    if passed.contains(&value) {
        return true;
    }
    match &func.value(value).kind {
        OpKind::ConstString(_)
        | OpKind::ObjectNew { .. }
        | OpKind::ArrayNew { .. }
        | OpKind::ConcatParts(_) => true,
        OpKind::Binary { op, .. } => *op == super::super::BinOp::Concat,
        OpKind::Call {
            callee: Callee::External(name),
            ..
        } => name == "nts_number_to_string",
        OpKind::BlockParam(_) => {
            passed.push(value);
            passed.len() < 8
                && func.blocks.iter().enumerate().any(|(block, it)| {
                    it.params
                        .iter()
                        .position(|&param| param == value)
                        .is_some_and(|at| {
                            arguments(func, block, at)
                                .into_iter()
                                .all(|arg| never_absent(func, arg, passed))
                        })
                })
        }
        _ => false,
    }
}

/// What each edge into `block` passes its parameter `at`.
fn arguments(func: &Func, block: usize, at: usize) -> Vec<ValueId> {
    use super::super::Terminator;
    let mut found = Vec::new();
    for from in &func.blocks {
        let mut pass = |target: super::super::BlockId, args: &[ValueId]| {
            if target.0 as usize == block {
                found.push(args[at]);
            }
        };
        match &from.terminator {
            Terminator::Jump { target, args } => pass(*target, args),
            Terminator::Branch {
                then_target,
                then_args,
                else_target,
                else_args,
                ..
            } => {
                pass(*then_target, then_args);
                pass(*else_target, else_args);
            }
            Terminator::Return(_) | Terminator::Unreachable | Terminator::FellThrough => {}
        }
    }
    found
}

/// What the arrays of one class are built as.
#[derive(Clone)]
struct Chosen {
    element: HirType,
    /// A null slot is `null`, and `undefined` otherwise.
    null: bool,
}

/// Give each chosen class its readers' type, and rewrite what names it.
fn retype(program: &mut Program, classes: &mut Classes, chosen: &FxHashMap<usize, Chosen>) {
    let mut new: FxHashMap<Place, Chosen> = FxHashMap::default();
    let places: Vec<(Place, usize)> = classes
        .places
        .iter()
        .map(|(place, &node)| (place.clone(), node))
        .collect();
    for (place, node) in places {
        if let Some(chose) = chosen.get(&classes.root(node)) {
            new.insert(place, chose.clone());
        }
    }
    let give = |ty: &mut HirType, place: &Place| {
        if let Some(chose) = new.get(place) {
            *ty = HirType::Managed(ManagedType::Array(Box::new(chose.element.clone())));
        }
    };
    for (index, global) in program.globals.iter_mut().enumerate() {
        let at = u32::try_from(index).expect("a program's globals fit a u32");
        give(&mut global.ty, &Place::Global(at));
    }
    for (index, func) in program.funcs.iter_mut().enumerate() {
        for (at, param) in func.params.iter_mut().enumerate() {
            give(&mut param.ty, &Place::Parameter(index, at));
        }
        give(&mut func.return_type, &Place::Result(index));
        let mut arrays = FxHashMap::default();
        for at in 0..func.values.len() {
            let id = ValueId(u32::try_from(at).expect("a function's values fit a u32"));
            let place = Place::Value(index, id);
            if let Some(chose) = new.get(&place) {
                give(&mut func.values[at].ty, &place);
                arrays.insert(id, chose.clone());
            }
        }
        if !arrays.is_empty() {
            Built { func, arrays }.rewrite();
        }
    }
}

/// A function some of whose `any[]`s are built as their readers' arrays.
struct Built<'a> {
    func: &'a mut Func,
    arrays: FxHashMap<ValueId, Chosen>,
}

impl Built<'_> {
    fn rewrite(&mut self) {
        for block in 0..self.func.blocks.len() {
            let ops = std::mem::take(&mut self.func.blocks[block].ops);
            let mut placed = Vec::with_capacity(ops.len());
            for id in ops {
                self.operation(id, &mut placed);
                placed.push(id);
            }
            self.func.blocks[block].ops = placed;
        }
    }

    /// What a slot of `array` holds for the value stored there: what was
    /// erased, or the null slot which means that absence.
    fn payload(&mut self, array: ValueId, value: ValueId, placed: &mut Vec<ValueId>) -> ValueId {
        let kind = &self.func.value(value).kind;
        if let OpKind::Erase { value, .. } = kind {
            return *value;
        }
        let absence = Op {
            kind: kind.clone(),
            ty: self.arrays[&array].element.clone(),
            origin: self.func.value(value).origin.clone(),
        };
        self.push(absence, placed)
    }

    fn push(&mut self, op: Op, placed: &mut Vec<ValueId>) -> ValueId {
        let at = ValueId(u32::try_from(self.func.values.len()).expect("HIR value limit"));
        self.func.values.push(op);
        placed.push(at);
        at
    }

    fn operation(&mut self, id: ValueId, placed: &mut Vec<ValueId>) {
        match self.func.value(id).kind.clone() {
            OpKind::Erase { value, absent, .. } if self.arrays.contains_key(&value) => {
                self.func.values[id.0 as usize].kind = OpKind::Erase {
                    value,
                    absent,
                    slots: if self.arrays[&value].null {
                        Absent::Null
                    } else {
                        Absent::Impossible
                    },
                };
            }
            OpKind::ArraySet {
                array,
                index,
                value,
                checked,
            } if self.arrays.contains_key(&array) => {
                let value = self.payload(array, value, placed);
                self.func.values[id.0 as usize].kind = OpKind::ArraySet {
                    array,
                    index,
                    value,
                    checked,
                };
            }
            OpKind::ArrayGet { array, index, .. } if self.arrays.contains_key(&array) => {
                self.read(id, array, index, placed);
            }
            OpKind::Call {
                callee: Callee::External(name),
                mut args,
                frame,
            } => {
                if let Some(chose) = args.first().and_then(|array| self.arrays.get(array))
                    && let Some((op, _)) = array_helpers::operation(&name)
                    && let Some(helper) =
                        Slots::of(&chose.element).and_then(|slots| array_helpers::helper(op, slots))
                {
                    args[1] = self.payload(args[0], args[1], placed);
                    self.func.values[id.0 as usize].kind = OpKind::Call {
                        callee: Callee::External(helper.to_owned()),
                        args,
                        frame,
                    };
                }
            }
            _ => {}
        }
    }

    /// The element as the `any[]` name reads it: a value, and `undefined` past
    /// the end.
    fn read(&mut self, id: ValueId, array: ValueId, index: ValueId, placed: &mut Vec<ValueId>) {
        let origin = self.func.value(id).origin.clone();
        let null = self.arrays[&array].null;
        let mut push = |kind: OpKind, ty: HirType| {
            let origin = origin.clone();
            self.push(Op { kind, ty, origin }, placed)
        };
        let erased = push(
            OpKind::Erase {
                value: array,
                absent: Absent::Impossible,
                slots: Absent::Impossible,
            },
            HirType::Erased,
        );
        let null_slot = push(
            OpKind::ConstInt(i128::from(if null { tags::NULL } else { tags::UNDEFINED })),
            HirType::Int {
                bits: 32,
                signed: false,
            },
        );
        self.func.values[id.0 as usize].kind = OpKind::Call {
            callee: Callee::External("nts_array_element".to_owned()),
            args: vec![erased, index, null_slot],
            frame: None,
        };
    }
}

/// Mark each `number[]` and `boolean[]` read out of an erased value as a view
/// of the tagged array that arrives, where only tagged ones do.
fn view(program: &mut Program) {
    let mut flow = Flow::of(program);
    let arrivals = flow.unchecked(program).arrivals;
    let mut classes = Classes::beside_erased(program);
    let Some(mut kept) = keep_their_slots(program, &mut classes) else {
        return;
    };
    let mut claims: FxHashMap<usize, Vec<(usize, ValueId)>> = FxHashMap::default();
    let mut readers: Vec<Reader> = Vec::new();
    for (index, func) in program.funcs.iter().enumerate() {
        for (id, op) in live(func) {
            let Some((value, element)) = claim(op) else {
                continue;
            };
            if !viewed(element) {
                continue;
            }
            let Some(root) = classes.value(index, func, id) else {
                continue;
            };
            let place = flow.value(index, value);
            readers.push(Reader {
                root,
                place,
                element: element.clone(),
            });
            let (arriving, all) = flow.kinds.of(arrivals[place]);
            if all && matches!(arriving.as_slice(), [HirType::Erased]) {
                claims.entry(root).or_default().push((index, id));
            } else {
                kept.insert(root);
            }
        }
    }
    if program.backend != Some(super::super::backend::Backend::Jvm) {
        alike(program, &mut flow, &mut classes, &readers, &mut kept);
    }
    for (root, claims) in claims {
        if kept.contains(&root) {
            continue;
        }
        for (index, id) in claims {
            mark(&mut program.funcs[index], id);
        }
    }
}

/// A name of numbers or booleans read out of an erased value.
struct Reader {
    root: usize,
    /// Where the value it is read out of is.
    place: usize,
    element: HirType,
}

/// Keep every reader of an array of no kind that one reader of the same element
/// which is `kept` shares it with. What is written first through any of them
/// says what the array holds, so one that fills it with tagged numbers would
/// stop one that joins or sorts it as plain ones. The JVM has no array of plain
/// numbers such an array could become, so there is nothing to keep alike there.
fn alike(
    program: &Program,
    flow: &mut Flow,
    classes: &mut Classes,
    readers: &[Reader],
    kept: &mut FxHashSet<usize>,
) {
    let mut open: FxHashSet<usize> = FxHashSet::default();
    for (index, func) in program.funcs.iter().enumerate() {
        for (id, op) in live(func) {
            if super::external(op).is_some_and(|(name, _)| name == UNSET) {
                open.extend(classes.value(index, func, id));
            }
        }
    }
    if open.is_empty() {
        return;
    }
    let mut places: FxHashSet<usize> = FxHashSet::default();
    for (index, func) in program.funcs.iter().enumerate() {
        for (id, op) in live(func) {
            if let OpKind::Erase { value, .. } = op.kind
                && let Some(root) = classes.value(index, func, value)
                && open.contains(&root)
            {
                places.insert(flow.value(index, id));
            }
        }
    }
    let arriving = flow.arrivals_with(program, &places);
    let mut elements: Vec<&HirType> = Vec::new();
    for reader in readers {
        if !elements.contains(&&reader.element) {
            elements.push(&reader.element);
        }
    }
    for element in elements {
        let mut shared = vec![0; arriving.len()];
        let mut followed: FxHashSet<usize> = FxHashSet::default();
        loop {
            let of_element = || readers.iter().filter(|reader| reader.element == *element);
            let from: VecDeque<usize> = of_element()
                .filter(|reader| {
                    kept.contains(&reader.root)
                        && arriving[reader.place] & BUILT != 0
                        && !followed.contains(&reader.place)
                })
                .map(|reader| reader.place)
                .collect();
            if from.is_empty() {
                break;
            }
            // Back to where the arrays they read were erased, and on to
            // everything that reads those.
            let mut back = vec![0; arriving.len()];
            for &place in &from {
                back[place] = BUILT;
            }
            followed.extend(&from);
            flow.grow_from(&mut back, from, true);
            let erased: VecDeque<usize> = places
                .iter()
                .copied()
                .filter(|&place| back[place] != 0)
                .collect();
            for &place in &erased {
                shared[place] = BUILT;
            }
            flow.grow_from(&mut shared, erased, false);
            let joined: Vec<usize> = of_element()
                .filter(|reader| shared[reader.place] != 0)
                .map(|reader| reader.root)
                .collect();
            kept.extend(joined);
        }
    }
}

/// Make the read `id` a view of the tagged array it reads.
fn mark(func: &mut Func, id: ValueId) {
    let op = func.value(id).clone();
    let read = ValueId(u32::try_from(func.values.len()).expect("HIR value limit"));
    func.values[id.0 as usize].kind = OpKind::Call {
        callee: Callee::External(VIEW.to_owned()),
        args: vec![read],
        frame: None,
    };
    func.values.push(Op {
        ty: array_of_values(),
        ..op
    });
    for block in &mut func.blocks {
        if let Some(at) = block.ops.iter().position(|&op| op == id) {
            block.ops.insert(at, read);
            return;
        }
    }
}
