//! The names of an array that has no kind yet.
//!
//! `items: any = []` in a field is made of no kind ([`super::UNSET`]), and a
//! name of any kind may come to hold it: `b.items as string[]` here and
//! `b.items as number[]` there. Nothing is wrong with either while it is empty.
//! **What is first written says what it holds**, so looking at one, or looping
//! over it, leaves it as it was, and only a write gives it a kind
//! ([`Licence::Fills`]).
//!
//! That leaves two things to ask wherever a name may be of such an array, which
//! the one check where the name was made ([`Licence::Slots`]) does not settle:
//!
//! - a write asks for the writer's kind, just before it;
//! - a read asks again where something may have filled the array since the name
//!   was last asked: `const xs = b.items as string[]; fill(b); xs[0]`.
//!
//! **Once it is empty again it has no kind again**, and the next write may give
//! it another: one scratch array holds names, is cleared, and then holds sizes.
//! So no answer outlasts a write by another name, and `xs.length = 0` asks
//! nothing of what `xs` holds, nor does an `unknown[]` made shorter: a name
//! whose length is set so is asked at its other uses, and not where it is made
//! or handed over ([`clear_any`]).
//!
//! A name keeps its answer from one function to the next. What a function is
//! handed or answers was asked by the one that hands it over, and what is kept
//! (a field, an element, a captured cell) is asked when it is read back.
//!
//! [`Classes`] says which names these are. A program that makes no such array
//! is not looked at, and a name no such array can reach costs nothing in one
//! that does.

use rustc_hash::{FxHashMap, FxHashSet};

use super::super::array_helpers::{self, ArrayOp};
use super::super::erased_arrays::{Needs, Takes, array_element, same_slots};
use super::super::slot_effects::{
    Around, Effect, effect,
    helpers::{Stores, helper_stores},
};
use super::super::{
    Absent, BlockId, Callee, Func, HirType, Licence, Op, OpKind, Program, Terminator, ValueId,
    holes, simplify, verify,
};
use super::{Classes, UNSET, VALUES, external, live};

/// Ask each name of an array with no kind yet for what its uses need.
pub(in crate::hir) fn settle(program: &mut Program) {
    let makes_one = |func: &Func| live(func).any(|(_, op)| is_unset(op));
    if !program.funcs.iter().any(makes_one) {
        return;
    }
    let mut names = names(program);
    let mut cleared = Vec::with_capacity(names.len());
    let mut asked = FxHashSet::default();
    for (index, func) in program.funcs.iter_mut().enumerate() {
        let here = clear_any(func, &names[index]);
        asked.extend(
            here.iter()
                .filter_map(|&value| match func.value(value).kind {
                    OpKind::Param(at) => Some((index, at as usize)),
                    _ => None,
                }),
        );
        cleared.push(here);
    }
    let needs = Needs::beside(program, &asked);
    for (index, func) in program.funcs.iter_mut().enumerate() {
        ask_where_kept(func, &needs, &mut names[index], &cleared[index]);
    }
    let fillers = Fillers::of(program, &needs, &names);
    for (index, func) in program.funcs.iter_mut().enumerate() {
        if !names[index].is_empty() {
            Walk::of(func, &needs, &fillers, &names[index], &cleared[index]).rewrite(func);
        }
    }
}

fn is_unset(op: &Op) -> bool {
    external(op).is_some_and(|(name, _)| name == UNSET)
}

/// What a name says of its array: the element, and what a null slot means.
#[derive(Clone)]
struct Name {
    element: HirType,
    slots: Absent,
}

type Names = FxHashMap<ValueId, Name>;

/// The names in each function that may be of an array with no kind yet.
fn names(program: &mut Program) -> Vec<Names> {
    let mut classes = Classes::beside_erased(program);
    // A read that was proved by the kinds erased where it reads is proved by
    // their names, and one of these has a name its slots need not keep.
    let mut renamed: Vec<HirType> = Vec::new();
    loop {
        let mut unset: FxHashMap<usize, Absent> = FxHashMap::default();
        for (index, func) in program.funcs.iter().enumerate() {
            for (id, op) in live(func) {
                let slots = match &op.kind {
                    _ if is_unset(op) => Absent::Impossible,
                    OpKind::Unerase { licence, slots, .. }
                        if array_element(&op.ty).is_some_and(|element| {
                            *licence == Licence::Slots
                                || *element == VALUES
                                || renamed.iter().any(|one| same_slots(one, element))
                        }) =>
                    {
                        *slots
                    }
                    _ => continue,
                };
                if let Some(root) = classes.value(index, func, id) {
                    let known = unset.entry(root).or_insert(slots);
                    if slots == Absent::Null {
                        *known = slots;
                    }
                }
            }
        }
        let mut names = Vec::with_capacity(program.funcs.len());
        let mut news = false;
        for (index, func) in program.funcs.iter().enumerate() {
            let mut here = Names::default();
            for (at, op) in func.values.iter().enumerate() {
                let id = ValueId(u32::try_from(at).expect("a function's values fit a u32"));
                if made_here(op) {
                    continue;
                }
                let Some(&slots) = classes
                    .value(index, func, id)
                    .and_then(|root| unset.get(&root))
                else {
                    continue;
                };
                let slots = match op.kind {
                    OpKind::Unerase { slots, .. } => slots,
                    _ => slots,
                };
                let element = array_element(&op.ty).expect("a class is of arrays").clone();
                here.insert(id, Name { element, slots });
            }
            for (_, op) in live(func) {
                if let OpKind::Erase { value, .. } = op.kind
                    && let Some(Name { element, .. }) = here.get(&value)
                    && *element != VALUES
                    && !renamed.iter().any(|one| same_slots(one, element))
                {
                    renamed.push(element.clone());
                    news = true;
                }
            }
            names.push(here);
        }
        if !news {
            return names;
        }
    }
}

/// Whether `op` makes an array of the kind its type says, or is none.
fn made_here(op: &Op) -> bool {
    match &op.kind {
        OpKind::ArrayNew { .. } | OpKind::ConstNull | OpKind::ConstUndefined => true,
        _ => external(op).is_some_and(|(name, _)| {
            matches!(array_helpers::operation(name), Some((ArrayOp::Concat, _)))
        }),
    }
}

/// Sets an array's length by what it says it holds, where it does not grow. One
/// that does is asked there for the slots of an `unknown[]`, or given them.
const CLEAR: &str = "nts_array_set_length_any";

/// Have each `xs.length = 0` empty the array whatever it holds, and each
/// `xs.length = n` of an `unknown[]` shorten it, and answer the names `xs` so
/// written. Nothing is asked where one of those is made, or by what
/// hands it on: `(b.items as number[]).length = 0` is right of names, and what
/// else its function does with the array is asked there.
fn clear_any(func: &mut Func, names: &Names) -> FxHashSet<ValueId> {
    let splices = discarded_splices(func, names);
    let calls: Vec<_> = live(func)
        .filter_map(|(id, _)| Some((id, length_set(func, id)?)))
        .filter(|&(id, array)| {
            names
                .get(&array)
                .is_some_and(|name| name.element == VALUES || empties(func, id))
        })
        .collect();
    for &(id, _) in &calls {
        if let OpKind::Call { callee, .. } = &mut func.values[id.0 as usize].kind {
            *callee = Callee::External(CLEAR.to_owned());
        }
    }
    for &id in splices.keys() {
        let op = &mut func.values[id.0 as usize];
        if let OpKind::Call { callee, args, .. } = &mut op.kind {
            *callee = Callee::External(CLEAR.to_owned());
            args.truncate(2);
            op.ty = HirType::Void;
        }
    }
    calls
        .into_iter()
        .chain(splices)
        .map(|(_, array)| array)
        .collect()
}

/// Removing every element with `splice(0)` and discarding the removed array
/// has the same effect as clearing the receiver. Its slots need no typed copy.
fn discarded_splices(func: &Func, names: &Names) -> FxHashMap<ValueId, ValueId> {
    let mut splices: FxHashMap<_, _> = live(func)
        .filter_map(|(id, op)| {
            let (name, [array, start, count]) = external(op)? else {
                return None;
            };
            (names.get(array).is_some_and(|name| name.element == VALUES)
                && matches!(array_helpers::operation(name), Some((ArrayOp::Splice, _)))
                && holes::constant_length_op(func.value(*start)) == Some(0)
                && matches!(func.value(*count).kind, OpKind::ConstFloat(n) if n == f64::INFINITY))
            .then_some((id, *array))
        })
        .collect();
    if !splices.is_empty() {
        for block in &func.blocks {
            for &id in &block.ops {
                for value in verify::reads(&func.value(id).kind).to_vec() {
                    splices.remove(&value);
                }
            }
            for value in verify::terminator_operands(&block.terminator) {
                splices.remove(&value);
            }
        }
    }
    splices
}

/// The array that operation `id` sets the length of.
fn length_set(func: &Func, id: ValueId) -> Option<ValueId> {
    let (name, args) = external(func.value(id))?;
    let (ArrayOp::SetLength, _) = array_helpers::operation(name)? else {
        return None;
    };
    args.first().copied()
}

/// Whether the length that operation `id` sets is zero.
fn empties(func: &Func, id: ValueId) -> bool {
    external(func.value(id))
        .and_then(|(_, args)| args.get(1))
        .is_some_and(|&length| holes::constant_length_op(func.value(length)) == Some(0))
}

/// The array that operation `id` may lengthen, and so give a kind, by [`CLEAR`].
fn lengthens(func: &Func, id: ValueId) -> Option<ValueId> {
    match external(func.value(id)) {
        Some((CLEAR, [array, ..])) if !empties(func, id) => Some(*array),
        _ => None,
    }
}

/// What a use needs of the array it is handed.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Want {
    Nothing,
    /// Slots of this kind, or none at all.
    Read,
    /// The same, in an array that says which kind: the result is made alike.
    Copy,
    /// Slots of this kind, and room for one.
    Write,
}

fn want(needs: &Needs, kind: &OpKind, value: ValueId) -> Want {
    if needs.takes(kind, value) != Takes::Slots {
        return Want::Nothing;
    }
    match kind {
        OpKind::ArraySet { array, .. } => {
            if *array == value {
                Want::Write
            } else {
                Want::Nothing
            }
        }
        // It is kept as it is, and asked when it is read back.
        OpKind::FieldSet { .. }
        | OpKind::OpenFieldSet { .. }
        | OpKind::GlobalSet { .. }
        | OpKind::ObjectNew { .. } => Want::Nothing,
        OpKind::Call {
            callee: Callee::Native(_),
            ..
        } => Want::Write,
        OpKind::Call {
            callee: Callee::External(name),
            args,
            ..
        } => helper_wants(name, args, value),
        _ => Want::Read,
    }
}

fn helper_wants(name: &str, args: &[ValueId], value: ValueId) -> Want {
    let receiver = args.first() == Some(&value);
    let Some((op, _)) = array_helpers::operation(name) else {
        let writes = name.starts_with("nts_array_")
            && name != "nts_array_sort_str"
            && helper_stores(name, false) != Stores::Nothing;
        return if writes { Want::Write } else { Want::Read };
    };
    match op {
        ArrayOp::Concat if receiver => Want::Copy,
        ArrayOp::Concat | ArrayOp::Extend if !receiver => Want::Read,
        ArrayOp::Push | ArrayOp::Unshift | ArrayOp::Open | ArrayOp::Extend | ArrayOp::SetLength
            if receiver =>
        {
            Want::Write
        }
        // Each of these does nothing to an empty array.
        _ if receiver => Want::Read,
        // The element, where it is itself an array.
        _ => Want::Nothing,
    }
}

/// Each name `kind` reads, and the most it needs of it.
fn wanted(needs: &Needs, names: &Names, kind: &OpKind) -> Vec<(ValueId, Want)> {
    let mut found: Vec<(ValueId, Want)> = Vec::new();
    for value in verify::reads(kind).to_vec() {
        if names.contains_key(&value) && !found.iter().any(|(one, _)| *one == value) {
            let want = want(needs, kind, value);
            if want != Want::Nothing {
                found.push((value, want));
            }
        }
    }
    found
}

/// The names the end of `block` hands on, but for those it hands to a name of
/// `cleared`.
fn handed(func: &Func, block: usize, names: &Names, cleared: &FxHashSet<ValueId>) -> Vec<ValueId> {
    let terminator = &func.blocks[block].terminator;
    let to = |target: &BlockId, args: &[ValueId]| {
        let params = &func.blocks[target.0 as usize].params;
        let pairs = args.iter().zip(params);
        pairs
            .filter(|(_, param)| !cleared.contains(param))
            .map(|(&arg, _)| arg)
            .collect::<Vec<_>>()
    };
    let mut found = match terminator {
        Terminator::Jump { target, args } => to(target, args),
        Terminator::Branch {
            then_target,
            then_args,
            else_target,
            else_args,
            ..
        } => {
            let mut all = to(then_target, then_args);
            all.extend(to(else_target, else_args));
            all
        }
        _ => verify::terminator_operands(terminator),
    };
    found.retain(|value| names.contains_key(value));
    found.sort_unstable();
    found.dedup();
    found
}

/// Whether what made `value` had asked it: what a function is handed, and what
/// one answers, was asked before.
fn asked_already(func: &Func, value: ValueId) -> bool {
    let op = func.value(value);
    match &op.kind {
        OpKind::Param(_) => !func.exported,
        OpKind::BlockParam(_) => true,
        OpKind::Unerase { licence, .. } => *licence == Licence::Slots,
        OpKind::Call { callee, .. } => match callee {
            Callee::Direct(_) | Callee::Closure { .. } | Callee::Virtual { .. } => true,
            Callee::External(_) => is_unset(op),
            Callee::Native(_) => false,
        },
        _ => false,
    }
}

/// Ask each name read back from where it was kept, before anything reads a slot
/// through it, and have every use read the name that was asked. One nothing
/// reads through, or of `cleared`, is asked only where something writes or reads.
fn ask_where_kept(func: &mut Func, needs: &Needs, names: &mut Names, cleared: &FxHashSet<ValueId>) {
    let mut read: FxHashSet<ValueId> = FxHashSet::default();
    for (at, block) in func.blocks.iter().enumerate() {
        for &id in &block.ops {
            let wants = wanted(needs, names, &func.value(id).kind);
            read.extend(
                wants
                    .into_iter()
                    .filter(|(_, want)| *want != Want::Write)
                    .map(|(value, _)| value),
            );
        }
        read.extend(handed(func, at, names, cleared));
    }
    read.retain(|value| !cleared.contains(value));
    for &name in names.keys() {
        if let OpKind::Unerase { licence, .. } = &mut func.values[name.0 as usize].kind
            && *licence == Licence::Slots
            && !read.contains(&name)
        {
            *licence = Licence::Class;
        }
    }
    read.retain(|&value| !asked_already(func, value));
    for &value in &read {
        if let OpKind::Unerase { licence, .. } = &mut func.values[value.0 as usize].kind {
            *licence = Licence::Slots;
        }
    }
    read.retain(|&value| !matches!(func.value(value).kind, OpKind::Unerase { .. }));
    if read.is_empty() {
        return;
    }
    let mut asked: FxHashMap<ValueId, ValueId> = FxHashMap::default();
    for block in 0..func.blocks.len() {
        let ops = std::mem::take(&mut func.blocks[block].ops);
        let mut placed = Vec::with_capacity(ops.len());
        // A parameter is there before the first operation is.
        if block == 0 {
            let mut params: Vec<ValueId> = read
                .iter()
                .copied()
                .filter(|&value| {
                    matches!(func.value(value).kind, OpKind::Param(_)) && !ops.contains(&value)
                })
                .collect();
            params.sort_unstable();
            for value in params {
                let checked = ask(func, &mut placed, value, &names[&value], Licence::Slots);
                asked.insert(value, checked);
            }
        }
        for id in ops {
            placed.push(id);
            if read.contains(&id) {
                let checked = ask(func, &mut placed, id, &names[&id], Licence::Slots);
                asked.insert(id, checked);
            }
        }
        func.blocks[block].ops = placed;
    }
    let new: FxHashSet<ValueId> = asked
        .values()
        .filter_map(|&checked| match func.value(checked).kind {
            OpKind::Unerase { value, .. } => Some(value),
            _ => None,
        })
        .collect();
    let of = |value: ValueId| asked.get(&value).copied().unwrap_or(value);
    for block in 0..func.blocks.len() {
        for at in 0..func.blocks[block].ops.len() {
            let id = func.blocks[block].ops[at];
            if !new.contains(&id) {
                simplify::substitute(&mut func.values[id.0 as usize].kind, of);
            }
        }
        simplify::substitute_terminator(&mut func.blocks[block].terminator, of);
    }
    for (value, checked) in asked {
        let name = names[&value].clone();
        names.insert(checked, name);
    }
}

/// Read `value` again under its own type, by `licence`.
fn ask(
    func: &mut Func,
    placed: &mut Vec<ValueId>,
    value: ValueId,
    name: &Name,
    licence: Licence,
) -> ValueId {
    let (ty, origin) = (
        func.value(value).ty.clone(),
        func.value(value).origin.clone(),
    );
    let mut push = |kind: OpKind, ty: HirType| {
        let at = ValueId(u32::try_from(func.values.len()).expect("HIR value limit"));
        let origin = origin.clone();
        func.values.push(Op { kind, ty, origin });
        placed.push(at);
        at
    };
    let erase = OpKind::Erase {
        value,
        absent: Absent::Undefined,
        slots: Absent::Impossible,
    };
    let erased = push(erase, HirType::Erased);
    let read = OpKind::Unerase {
        value: erased,
        failure: None,
        licence,
        slots: name.slots,
    };
    push(read, ty)
}

/// What may give an array with no kind one.
struct Fillers {
    around: Around,
    /// The functions that may, through what they call as well.
    functions: FxHashSet<String>,
    /// Whether anything in the program does.
    any: bool,
}

/// The arrays an operation may have given a kind.
enum Filled<'a> {
    None,
    /// One of this element.
    Of(&'a HirType),
    Any,
}

impl Fillers {
    fn of(program: &Program, needs: &Needs, names: &[Names]) -> Self {
        let mut fillers = Self {
            around: Around::of(program),
            functions: FxHashSet::default(),
            any: false,
        };
        let writes = |func: &Func, names: &Names| {
            live(func).any(|(id, op)| {
                lengthens(func, id).is_some()
                    || wanted(needs, names, &op.kind)
                        .iter()
                        .any(|(_, want)| *want == Want::Write)
            })
        };
        for (func, names) in program.funcs.iter().zip(names) {
            if writes(func, names) {
                fillers.any = true;
                fillers.functions.insert(func.name.clone());
            }
        }
        loop {
            let before = fillers.functions.len();
            for func in &program.funcs {
                if !fillers.functions.contains(&func.name)
                    && live(func)
                        .any(|(id, _)| !matches!(fillers.by_running(func, id), Filled::None))
                {
                    fillers.functions.insert(func.name.clone());
                }
            }
            if fillers.functions.len() == before {
                return fillers;
            }
        }
    }

    /// What the code that operation `id` runs may have filled.
    fn by_running(&self, func: &Func, id: ValueId) -> Filled<'static> {
        if !self.any {
            return Filled::None;
        }
        let may = match effect(func, id, self.around) {
            Effect::Calls(name) => self.functions.contains(name),
            Effect::Dispatches(_) | Effect::Through | Effect::Runs | Effect::Suspends => true,
            _ => false,
        };
        if may { Filled::Any } else { Filled::None }
    }
}

/// What is known of a name at one point of its function.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Known {
    /// Something may have given its array another kind since it was asked.
    Stale,
    /// Its array has the name's kind, or none.
    Asked,
    /// Its array has the name's kind, and room for more of it.
    Given,
}

/// The names of one function, and what is known of each where a block starts.
struct Walk<'a> {
    needs: &'a Needs,
    fillers: &'a Fillers,
    names: &'a Names,
    cleared: &'a FxHashSet<ValueId>,
    places: FxHashMap<ValueId, usize>,
    starts: Vec<Vec<Known>>,
}

impl<'a> Walk<'a> {
    fn of(
        func: &Func,
        needs: &'a Needs,
        fillers: &'a Fillers,
        names: &'a Names,
        cleared: &'a FxHashSet<ValueId>,
    ) -> Self {
        let mut order: Vec<ValueId> = names.keys().copied().collect();
        order.sort_unstable();
        let places: FxHashMap<ValueId, usize> = order.iter().copied().zip(0..).collect();
        // A parameter is known where its block starts, and every other name
        // where it is made; until then nothing reads it.
        let mut starts = vec![vec![Known::Given; order.len()]; func.blocks.len()];
        let made = |name: ValueId| Self::made(func, name, cleared);
        for (&name, &place) in &places {
            match func.value(name).kind {
                OpKind::Param(_) => starts[0][place] = made(name),
                OpKind::BlockParam(_) => {
                    for (block, start) in func.blocks.iter().zip(&mut starts) {
                        if block.params.contains(&name) {
                            start[place] = made(name);
                        }
                    }
                }
                _ => {}
            }
        }
        let mut walk = Self {
            needs,
            fillers,
            names,
            cleared,
            places,
            starts,
        };
        let mut waiting: Vec<usize> = (0..func.blocks.len()).rev().collect();
        while let Some(block) = waiting.pop() {
            for (to, mut known) in walk.ends(func, block) {
                // What the edge hands the block is another array, asked there.
                for param in &func.blocks[to.0 as usize].params {
                    if let Some(&place) = walk.places.get(param) {
                        known[place] = made(*param);
                    }
                }
                let start = &mut walk.starts[to.0 as usize];
                let mut lower = false;
                for (one, other) in start.iter_mut().zip(known) {
                    if other < *one {
                        *one = other;
                        lower = true;
                    }
                }
                if lower && !waiting.contains(&(to.0 as usize)) {
                    waiting.push(to.0 as usize);
                }
            }
        }
        walk
    }

    /// What is known of `value` where it is made.
    fn made(func: &Func, value: ValueId, cleared: &FxHashSet<ValueId>) -> Known {
        if asked_already(func, value) && !cleared.contains(&value) {
            Known::Asked
        } else {
            Known::Stale
        }
    }

    /// What is known on each way out of `block`, an `await` that rejects into
    /// its handler included.
    fn ends(&self, func: &Func, block: usize) -> Vec<(BlockId, Vec<Known>)> {
        let mut known = self.starts[block].clone();
        let mut ends = Vec::new();
        for &id in &func.blocks[block].ops {
            let wants = wanted(self.needs, self.names, &func.value(id).kind);
            for &(value, want) in &wants {
                self.ask(&mut known, value, want);
            }
            self.pass(&mut known, func, id, &wants);
            if let OpKind::Await {
                rejects_to: Some(rejection),
                ..
            } = &func.value(id).kind
            {
                ends.push((rejection.handler, known.clone()));
            }
        }
        for value in handed(func, block, self.names, self.cleared) {
            self.ask(&mut known, value, Want::Read);
        }
        match &func.blocks[block].terminator {
            Terminator::Jump { target, .. } => ends.push((*target, known)),
            Terminator::Branch {
                then_target,
                else_target,
                ..
            } => {
                ends.push((*then_target, known.clone()));
                ends.push((*else_target, known));
            }
            Terminator::Return(_) | Terminator::Unreachable | Terminator::FellThrough => {}
        }
        ends
    }

    /// The check a use of `value` needs before it, which is then known.
    fn ask(&self, known: &mut [Known], value: ValueId, want: Want) -> Option<Licence> {
        let known = &mut known[self.places[&value]];
        let (licence, then) = match (want, *known) {
            (Want::Nothing, _) | (_, Known::Given) | (Want::Read, Known::Asked) => return None,
            (Want::Read, Known::Stale) => (Licence::Slots, Known::Asked),
            (Want::Copy, _) => (Licence::Copies, Known::Asked),
            (Want::Write, _) => (Licence::Fills, Known::Given),
        };
        *known = then;
        Some(licence)
    }

    /// What is known once operation `id` ran, which wrote to those of `wants`
    /// that say so.
    fn pass(&self, known: &mut [Known], func: &Func, id: ValueId, wants: &[(ValueId, Want)]) {
        let mut filled = self.fillers.by_running(func, id);
        let writes = wants.iter().filter(|(_, want)| *want == Want::Write);
        for value in writes.map(|(value, _)| *value).chain(lengthens(func, id)) {
            if matches!(filled, Filled::None) {
                filled = self
                    .names
                    .get(&value)
                    .map_or(Filled::Any, |name| Filled::Of(&name.element));
            }
        }
        for (name, &place) in &self.places {
            let may = match filled {
                Filled::None => break,
                Filled::Of(element) => !same_slots(element, &self.names[name].element),
                Filled::Any => true,
            };
            if may {
                known[place] = Known::Stale;
            }
        }
        // Empty, it is right under the name that emptied it as under any.
        if let Some((CLEAR, [array, ..])) = external(func.value(id))
            && empties(func, id)
            && let Some(&place) = self.places.get(array)
        {
            known[place] = known[place].max(Known::Asked);
        }
        if let Some(&place) = self.places.get(&id) {
            known[place] = Self::made(func, id, self.cleared);
        }
    }

    /// Place each check before the use that needs it.
    fn rewrite(&self, func: &mut Func) {
        for block in 0..func.blocks.len() {
            let mut known = self.starts[block].clone();
            let ops = std::mem::take(&mut func.blocks[block].ops);
            let mut placed = Vec::with_capacity(ops.len());
            for id in ops {
                let wants = wanted(self.needs, self.names, &func.value(id).kind);
                let asked = self.checks(func, &mut placed, &mut known, &wants);
                self.pass(&mut known, func, id, &wants);
                if !asked.is_empty() {
                    let of = |value: ValueId| asked.get(&value).copied().unwrap_or(value);
                    simplify::substitute(&mut func.values[id.0 as usize].kind, of);
                }
                placed.push(id);
            }
            let wants: Vec<(ValueId, Want)> = handed(func, block, self.names, self.cleared)
                .into_iter()
                .map(|value| (value, Want::Read))
                .collect();
            let asked = self.checks(func, &mut placed, &mut known, &wants);
            let of = |value: ValueId| asked.get(&value).copied().unwrap_or(value);
            simplify::substitute_terminator(&mut func.blocks[block].terminator, of);
            func.blocks[block].ops = placed;
        }
    }

    fn checks(
        &self,
        func: &mut Func,
        placed: &mut Vec<ValueId>,
        known: &mut [Known],
        wants: &[(ValueId, Want)],
    ) -> FxHashMap<ValueId, ValueId> {
        wants
            .iter()
            .filter_map(|&(value, want)| {
                let licence = self.ask(known, value, want)?;
                let checked = ask(func, placed, value, &self.names[&value], licence);
                Some((value, checked))
            })
            .collect()
    }
}
