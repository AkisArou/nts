//! Arrays the program sees under two element types: a `number[]` that is also
//! an `unknown[]`.
//!
//! TypeScript lets one array have both names, and a write through the wide one
//! reaches the narrow one, so nothing here copies: a copy would lose it. What
//! differs is the slot. A `number[]` holds eight-byte numbers and an
//! `unknown[]` tagged values, and one array has one kind of slot. The lowering
//! marks each place one becomes the other ([`VIEW`]) and this pass, over the
//! whole program, chooses.
//!
//! # Which arrays
//!
//! Every place an array can be -- a value, a parameter, a result, a module
//! binding -- is joined with each place it flows to or from, so a class of
//! joined places holds whatever arrays reach any of them. A place inside
//! something else (a field, an element, a captured cell, an erased value) is
//! known by its element type alone, and so is every place of a function that is
//! called through a table or a closure: all of them of one element type are one
//! place ([`Place::Held`]). That joins more than flows, never less.
//!
//! A class every place of which names one kind of slot keeps it, so a program
//! with no view compiles exactly as before. A class with two holds values:
//!
//! - its narrow places are retyped, its stores erase what they store and its
//!   helpers become the value ones (`array_helpers`);
//! - a read through a narrow name is a **claim**
//!   ([`Licence::RepresentationClaim`](super::Licence::RepresentationClaim)), as a
//!   `Map`'s is: what was written through the wide name reads back as it is
//!   where the use takes any value, and stops by name where a use needs a
//!   number and there is none (`claims`).
//!
//! So does the result of a `map` that may pass over an index with no element:
//! the hole it leaves is a value ([`walks`]).
//!
//! # What is refused
//!
//! A class whose storage is not this program's to choose -- a host fills an
//! exported function's parameter, a C function reads the block -- cannot hold
//! values. Neither can one of the arrays inside what the host holds: the rows of
//! a `number[][]`, a field, what a promise settles with ([`host`]). Each function
//! that views an array of such a class is refused at the view, as it was when no
//! view compiled.

use nts_diagnostics::Location;
use rustc_hash::{FxHashMap, FxHashSet};

mod claimed;
mod reference_families;
pub(super) use reference_families::settle as reference_families;
mod gaps;
mod host;
pub(super) mod unset;
mod walks;

use self::host::Host;
use self::walks::Walks;
use super::array_helpers::{self, ArrayOp, Slots};
use super::{
    Absent, ArrayFill, BinOp, Callee, Func, HirType, ManagedType, Op, OpKind, Program, Terminator,
    UnOp, ValueId, tags, verify,
};

/// The lowering's mark where an array of one kind of slot takes the type of
/// another: its result is its argument.
pub(super) const VIEW: &str = "nts_array_view";
/// An empty array of no kind yet, which the first write gives one
/// (`claimed::leave_open`, `unset`).
pub(super) const UNSET: &str = "nts_array_unset";
/// The lowering's mark for `typeof` of an element read through a narrow name,
/// which the element answers where its array holds values.
pub(super) const TYPEOF: &str = "nts_array_element_typeof";
/// Truthiness of a tested read follows the slot's settled representation.
pub(super) const TRUTHY: &str = "nts_array_element_truthy";

/// The lowering's mark for a comparator sort of numbers or booleans, whose
/// passes compare every slot as one: an array that may hold anything else has
/// no place there.
pub(super) const ORDERS: &str = "nts_array_orders_narrow";
/// The lowering's mark where the narrow type of an element, or of a variable at
/// module scope, alone decided that it is there, and what runs when it is not
/// was never lowered (`xs[0] ?? other`).
pub(super) const PRESENT: &str = "nts_array_elements_present";

/// A comparison of an element read through a narrow name with an absence,
/// which its tag answers where its array holds values and which is a constant
/// everywhere else.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct AbsenceTest {
    mark: &'static str,
    undefined: bool,
    null: bool,
    negated: bool,
}

const ABSENCE_TESTS: [AbsenceTest; 6] = [
    AbsenceTest::row("nts_array_element_is_undefined", (true, false), false),
    AbsenceTest::row("nts_array_element_is_not_undefined", (true, false), true),
    AbsenceTest::row("nts_array_element_is_null", (false, true), false),
    AbsenceTest::row("nts_array_element_is_not_null", (false, true), true),
    AbsenceTest::row("nts_array_element_is_absent", (true, true), false),
    AbsenceTest::row("nts_array_element_is_not_absent", (true, true), true),
];

impl AbsenceTest {
    const fn row(mark: &'static str, (undefined, null): (bool, bool), negated: bool) -> Self {
        Self {
            mark,
            undefined,
            null,
            negated,
        }
    }

    /// The mark for one comparison: `==` asks about both absences and `===`
    /// about the one it names.
    pub(super) fn mark(loose: bool, tag: u32, negated: bool) -> &'static str {
        let undefined = loose || tag == tags::UNDEFINED;
        let null = loose || tag == tags::NULL;
        ABSENCE_TESTS
            .iter()
            .find(|test| (test.undefined, test.null, test.negated) == (undefined, null, negated))
            .expect("every comparison with an absence has a row")
            .mark
    }

    fn named(name: &str) -> Option<Self> {
        ABSENCE_TESTS.iter().copied().find(|test| test.mark == name)
    }
}

/// Whether a mark asks about the element a read answers, rather than using it.
fn asks_the_element(name: &str) -> bool {
    matches!(name, TYPEOF | TRUTHY) || AbsenceTest::named(name).is_some()
}

/// Whether a slot of an array of `element` may turn out to hold a tagged value.
pub(super) fn may_hold_values(element: &HirType) -> bool {
    matches!(
        Slots::of(element),
        Some(Slots::Numbers | Slots::Booleans | Slots::Values)
    )
}

/// Whether an array of `from` may be seen as one of `to`: kinds a read can
/// claim back, and no reference among them, whose absence a slot spells in a
/// way its type does not say.
pub(super) fn viewable(from: &HirType, to: &HirType) -> bool {
    let kind = |element: &HirType| {
        Slots::of(element)
            .filter(|slots| matches!(slots, Slots::Numbers | Slots::Booleans | Slots::Values))
    };
    matches!((kind(from), kind(to)), (Some(from), Some(to))
        if from != to && (from == Slots::Values || to == Slots::Values))
}

/// A view that stays refused, and the function it is in.
pub(super) struct Refused {
    pub(super) function: String,
    pub(super) location: Location,
    pub(super) reason: String,
}

/// Choose each array's slots and drop the lowering's marks. A function whose
/// view cannot be honoured leaves the program and is answered.
pub(super) fn settle(program: &mut Program) -> Vec<Refused> {
    let mut refused = Vec::new();
    for func in &mut program.funcs {
        super::holes::values::drop_unseen(func);
    }
    claimed::settle(program);
    let mut walks = Walks::of(program);
    if has_views(program) || walks.may_leave_holes(program) {
        loop {
            let mut classes = Classes::of(program);
            classes.leave_holes(program, &walks);
            let cut = classes.unhonoured(program);
            if cut.is_empty() {
                widen(program, &mut classes);
                widen_bindings(program);
                break;
            }
            let names: FxHashSet<&str> = cut.iter().map(|view| view.function.as_str()).collect();
            program
                .funcs
                .retain(|func| !names.contains(func.name.as_str()));
            refused.extend(cut);
            walks = Walks::of(program);
        }
    }
    walks.answer(program);
    refused.extend(answer_presence(program));
    for func in &mut program.funcs {
        fold_marks(func);
    }
    refused
}

/// `index in array` where the slots are numbers or booleans: the range, since
/// such a slot is never a hole -- unless the program makes an array of them
/// with `new Array(n)`, whose slots cannot say they are holes. Then each
/// function that asks is refused.
fn answer_presence(program: &mut Program) -> Vec<Refused> {
    let asks = |func: &Func, id: ValueId| match external(func.value(id)) {
        Some((super::holes::values::HAS_INDEX, args))
            if func.value(args[0]).ty != array_of_values() =>
        {
            Some((args[0], args[1]))
        }
        _ => None,
    };
    let makes_holes = program.funcs.iter().flat_map(live).any(|(_, op)| {
        matches!(
            op.kind,
            OpKind::ArrayNew {
                fill: ArrayFill::Holes,
                ..
            }
        ) && element(&op.ty).is_some_and(|element| *element != VALUES)
    });
    let mut refused = Vec::new();
    program.funcs.retain_mut(|func| {
        let asked: Vec<ValueId> = live(func)
            .map(|(id, _)| id)
            .filter(|&id| asks(func, id).is_some())
            .collect();
        if let (true, Some(&first)) = (makes_holes, asked.first()) {
            refused.push(Refused {
                function: func.name.clone(),
                location: func.value(first).origin.location,
                reason: "whether an array has an index, in a program whose `new Array(n)` leaves \
                         holes in elements with no room to say so"
                    .to_owned(),
            });
            return false;
        }
        for id in asked {
            let (array, index) = asks(func, id).expect("asked above");
            in_range(func, id, array, index);
        }
        true
    });
    refused
}

/// Make `id` whether `index` is one of `array`'s.
fn in_range(func: &mut Func, id: ValueId, array: ValueId, index: ValueId) {
    let origin = func.value(id).origin.clone();
    let mut placed = Vec::new();
    let mut push = |kind: OpKind, ty: HirType| {
        let at = ValueId(u32::try_from(func.values.len()).expect("HIR value limit"));
        func.values.push(Op {
            kind,
            ty,
            origin: origin.clone(),
        });
        placed.push(at);
        at
    };
    let zero = push(OpKind::ConstFloat(0.0), HirType::NUMBER);
    let length = push(OpKind::Length(array), HirType::NUMBER);
    let whole = push(
        OpKind::Unary {
            op: UnOp::Trunc,
            operand: index,
        },
        HirType::NUMBER,
    );
    let mut test = |op, lhs, rhs| push(OpKind::Binary { op, lhs, rhs }, HirType::Bool);
    let from_the_start = test(BinOp::Ge, index, zero);
    let before_the_end = test(BinOp::Lt, index, length);
    let is_whole = test(BinOp::Eq, index, whole);
    let within = test(BinOp::BitAnd, from_the_start, before_the_end);
    func.values[id.0 as usize].kind = OpKind::Binary {
        op: BinOp::BitAnd,
        lhs: within,
        rhs: is_whole,
    };
    for block in &mut func.blocks {
        if let Some(at) = block.ops.iter().position(|&op| op == id) {
            block.ops.splice(at..at, placed);
            break;
        }
    }
}

/// Whether lowering marked an array as seen under two element types, so that
/// [`settle`] may yet cut the body that sees it so.
pub(super) fn has_views(program: &Program) -> bool {
    program
        .funcs
        .iter()
        .flat_map(live)
        .any(|(_, op)| external(op).is_some_and(|(name, _)| name == VIEW))
}

/// Every operation some block holds.
pub(super) fn live(func: &Func) -> impl Iterator<Item = (ValueId, &Op)> {
    func.blocks
        .iter()
        .flat_map(|block| &block.ops)
        .map(|&id| (id, func.value(id)))
}

fn external(op: &Op) -> Option<(&str, &[ValueId])> {
    match &op.kind {
        OpKind::Call {
            callee: Callee::External(name),
            args,
            ..
        } => Some((name, args)),
        _ => None,
    }
}

/// The element of an array whose slots this pass may choose; `None` for any
/// other type, an array of references included.
fn element(ty: &HirType) -> Option<&HirType> {
    match ty {
        HirType::Managed(ManagedType::Array(element))
            if matches!(
                Slots::of(element),
                Some(Slots::Numbers | Slots::Booleans | Slots::Values)
            ) =>
        {
            Some(element)
        }
        _ => None,
    }
}

/// Somewhere an array can be.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Place {
    Value(usize, ValueId),
    Parameter(usize, usize),
    Result(usize),
    Global(u32),
    /// Anywhere inside something else, by the element type it is held at.
    Held(HirType),
}

#[derive(Default)]
struct Class {
    values: bool,
    narrow: bool,
    /// A `map` may leave it a hole, which only a value can be.
    holes: bool,
    /// What reads or fills the block at a width of its own.
    fixed: Option<String>,
    /// The same of an array it names as one of values.
    pinned: Option<String>,
}

/// The runtime helpers that put an array in a promise and take it out again,
/// by its pointer: what they pass keeps its slots, and may be any array held at
/// its element type.
const PASSES: [&str; 2] = ["nts_promise_fulfill_tagged", "nts_promise_reference"];

/// The places, joined.
#[derive(Default)]
struct Classes {
    places: FxHashMap<Place, usize>,
    parents: Vec<usize>,
    /// Each root's class.
    of_root: Vec<Class>,
    /// Whether these are the places `claimed` asks about, which follows erased
    /// values itself: an `any[]` put in one is not held there, nor is an array
    /// read out of one. Arrays of references have places too, though this pass
    /// chooses no slots for them.
    follows: bool,
}

impl Classes {
    fn of(program: &Program) -> Self {
        Self::default().joined(program)
    }

    /// The places of every array, one of references included, where something
    /// else follows what an erased value holds.
    fn beside_erased(program: &Program) -> Self {
        let classes = Self {
            follows: true,
            ..Self::default()
        };
        classes.joined(program)
    }

    fn joined(self, program: &Program) -> Self {
        let mut classes = self;
        let functions: FxHashMap<&str, usize> = program
            .funcs
            .iter()
            .enumerate()
            .map(|(index, func)| (func.name.as_str(), index))
            .collect();
        let tabled = tabled(program);
        let mut host = Host::of(program, &functions);
        classes.published(program, &functions, &mut host);
        for (index, func) in program.funcs.iter().enumerate() {
            classes.signature(index, func, tabled.contains(func.name.as_str()), &mut host);
            classes.edges(index, func);
            for (at, op) in func.values.iter().enumerate() {
                if matches!(op.kind, OpKind::Param(_)) {
                    let id = ValueId(u32::try_from(at).expect("a function's values fit a u32"));
                    classes.operation(program, &mut host, (index, func), id, op);
                }
            }
            for (id, op) in live(func) {
                classes.operation(program, &mut host, (index, func), id, op);
            }
        }
        classes
    }

    /// The node of `place`, which holds an array of `ty`; `None` where `ty` is
    /// not one of the arrays this pass is about.
    fn node(&mut self, place: Place, ty: &HirType) -> Option<usize> {
        let element = self.element(ty)?;
        let wide = Slots::of(element) == Some(Slots::Values);
        let next = self.parents.len();
        let node = *self.places.entry(place).or_insert(next);
        if node == next {
            self.parents.push(next);
            self.of_root.push(Class::default());
        }
        let root = self.root(node);
        self.of_root[root].values |= wide;
        self.of_root[root].narrow |= !wide;
        Some(root)
    }

    /// The element of an array these places are about.
    fn element<'t>(&self, ty: &'t HirType) -> Option<&'t HirType> {
        match ty {
            HirType::Managed(ManagedType::Array(element)) if self.follows => Some(element),
            _ => element(ty),
        }
    }

    fn root(&mut self, mut node: usize) -> usize {
        while self.parents[node] != node {
            self.parents[node] = self.parents[self.parents[node]];
            node = self.parents[node];
        }
        node
    }

    fn join(&mut self, one: Option<usize>, other: Option<usize>) {
        let (Some(one), Some(other)) = (one, other) else {
            return;
        };
        let (one, other) = (self.root(one), self.root(other));
        if one == other {
            return;
        }
        self.parents[other] = one;
        let from = std::mem::take(&mut self.of_root[other]);
        let into = &mut self.of_root[one];
        into.values |= from.values;
        into.narrow |= from.narrow;
        into.holes |= from.holes;
        into.pinned = into.pinned.take().or(from.pinned);
        into.fixed = into.fixed.take().or(from.fixed);
    }

    fn value(&mut self, index: usize, func: &Func, id: ValueId) -> Option<usize> {
        self.node(Place::Value(index, id), &func.value(id).ty)
    }

    /// `id`'s array joined with every one held at its element type.
    fn holds(&mut self, index: usize, func: &Func, id: ValueId) {
        let ty = &func.value(id).ty;
        let Some(element) = self.element(ty) else {
            return;
        };
        let held = self.node(Place::Held(element.clone()), ty);
        let value = self.value(index, func, id);
        self.join(value, held);
    }

    /// Something this pass does not compile reads or fills the array at
    /// `node`, which its code names `ty`. An array it names as one of values is
    /// what a widened class is, so only a narrow name keeps the class narrow.
    fn fix(&mut self, node: Option<usize>, ty: &HirType, why: impl FnOnce() -> String) {
        let values = element(ty).and_then(Slots::of) == Some(Slots::Values);
        let Some(node) = node else {
            return;
        };
        let root = self.root(node);
        let class = &mut self.of_root[root];
        let reason = if values {
            &mut class.pinned
        } else {
            &mut class.fixed
        };
        reason.get_or_insert_with(why);
    }

    /// Something this pass does not compile holds a value of `ty` at `node`: the
    /// array there keeps the slots its type names, and so does each array inside
    /// the value, which is a held one.
    fn host_holds(
        &mut self,
        host: &mut Host,
        node: Option<usize>,
        ty: &HirType,
        why: impl Fn() -> String,
    ) {
        self.fix(node, ty, &why);
        for element in host.inside(ty) {
            let array = HirType::Managed(ManagedType::Array(Box::new(element.clone())));
            let held = self.node(Place::Held(element), &array);
            self.fix(held, &array, &why);
        }
    }

    /// The external function `name` takes or answers the value of `ty` at
    /// `node`. It may keep an array it takes, and answer one it kept, so each is
    /// a held one.
    fn helper_holds(
        &mut self,
        host: &mut Host,
        name: &str,
        node: Option<usize>,
        ty: &HirType,
        why: impl Fn() -> String,
    ) {
        if let Some(element) = self.element(ty) {
            let held = self.node(Place::Held(element.clone()), ty);
            self.join(node, held);
        }
        if PASSES.contains(&name) {
            return;
        }
        if host.has(name) {
            self.host_holds(host, node, ty, why);
        } else {
            self.fix(node, ty, why);
        }
    }

    /// The module bindings a host reads, and the methods a foreign runtime calls.
    fn published(
        &mut self,
        program: &Program,
        functions: &FxHashMap<&str, usize>,
        host: &mut Host,
    ) {
        let mut globals: Vec<u32> = program.external_globals().into_iter().collect();
        globals.sort_unstable();
        for at in globals {
            let global = &program.globals[at as usize];
            let node = self.node(Place::Global(at), &global.ty);
            self.host_holds(host, node, &global.ty, || {
                format!("`{}` is exported, and its importer reads it", global.name)
            });
        }
        let called = program
            .foreign_classes
            .iter()
            .flat_map(|class| &class.methods)
            .filter_map(|method| functions.get(method.function.as_str()));
        for &index in called {
            let func = &program.funcs[index];
            for (place, ty) in signature_places(index, func) {
                let node = self.node(place, ty);
                self.host_holds(host, node, ty, || {
                    format!("a foreign runtime calls `{}`", func.name)
                });
            }
        }
    }

    /// A function's parameters and its result: places of their own where every
    /// call names the function, and otherwise held ones.
    fn signature(&mut self, index: usize, func: &Func, tabled: bool, host: &mut Host) {
        for (place, ty) in signature_places(index, func) {
            let node = self.node(place, ty);
            if let (true, Some(element)) = (tabled, self.element(ty)) {
                let held = self.node(Place::Held(element.clone()), ty);
                self.join(node, held);
            }
            if func.exported {
                self.host_holds(host, node, ty, || {
                    format!("`{}` is exported, and its caller chooses", func.name)
                });
            }
        }
    }

    /// The arrays each edge passes to its block's parameters, and those a
    /// function returns.
    fn edges(&mut self, index: usize, func: &Func) {
        let mut pass = |target: super::BlockId, args: &[ValueId]| {
            for (&param, &arg) in func.blocks[target.0 as usize].params.iter().zip(args) {
                let (param, arg) = (self.value(index, func, param), self.value(index, func, arg));
                self.join(param, arg);
            }
        };
        for block in &func.blocks {
            match &block.terminator {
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
        for block in &func.blocks {
            if let Terminator::Return(Some(value)) = block.terminator {
                let value = self.value(index, func, value);
                let result = self.node(Place::Result(index), &func.return_type);
                self.join(value, result);
            }
        }
    }

    fn operation(
        &mut self,
        program: &Program,
        host: &mut Host,
        (index, func): (usize, &Func),
        id: ValueId,
        op: &Op,
    ) {
        let functions = host.functions;
        match &op.kind {
            // An array made here, or asked something no slot answers.
            OpKind::ArrayNew { .. }
            | OpKind::BlockParam(_)
            | OpKind::ConstNull
            | OpKind::ConstUndefined
            | OpKind::Length(_)
            | OpKind::IndexPresent { .. }
            | OpKind::KeyIndex { .. }
            | OpKind::Binary { .. }
            | OpKind::Retain(_)
            | OpKind::Release(_) => {}
            OpKind::Unerase { .. } if self.follows => {}
            OpKind::Erase { value, .. }
                if self.follows && func.value(*value).ty == array_of_values() => {}
            OpKind::Param(at) => {
                let at = *at as usize;
                let value = self.value(index, func, id);
                let param = self.node(Place::Parameter(index, at), &func.params[at].ty);
                self.join(value, param);
            }
            OpKind::GlobalGet(global) | OpKind::GlobalSet { global, .. } => {
                let held = match op.kind {
                    OpKind::GlobalSet { value, .. } => value,
                    _ => id,
                };
                let value = self.value(index, func, held);
                let place = program
                    .globals
                    .get(*global as usize)
                    .and_then(|entry| self.node(Place::Global(*global), &entry.ty));
                self.join(value, place);
            }
            // The array it reads or writes is not passed on; an element that is
            // itself an array is.
            OpKind::ArrayGet { .. } => self.holds(index, func, id),
            OpKind::ArraySet { value, .. } => self.holds(index, func, *value),
            OpKind::Call {
                callee: Callee::Direct(name),
                args,
                ..
            } if functions.contains_key(name.as_str()) => {
                let target = functions[name.as_str()];
                let callee = &program.funcs[target];
                for (at, (&arg, param)) in args.iter().zip(&callee.params).enumerate() {
                    let arg = self.value(index, func, arg);
                    let param = self.node(Place::Parameter(target, at), &param.ty);
                    self.join(arg, param);
                }
                let answer = self.value(index, func, id);
                let result = self.node(Place::Result(target), &callee.return_type);
                self.join(answer, result);
            }
            OpKind::Call {
                callee: Callee::External(name),
                args,
                ..
            } => self.helper(host, (index, func), id, name, args),
            OpKind::Call {
                callee: Callee::Native(_),
                args,
                ..
            } => {
                for &array in args.iter().chain([&id]) {
                    let node = self.value(index, func, array);
                    self.host_holds(host, node, &func.value(array).ty, || {
                        "a C function reads it".to_owned()
                    });
                }
            }
            // C calls the closure's body itself.
            OpKind::NativeBridge { closure, .. } => {
                self.host_holds(host, None, &func.value(*closure).ty, || {
                    "C calls a function that takes it".to_owned()
                });
            }
            kind => {
                for array in verify::reads(kind).to_vec() {
                    self.holds(index, func, array);
                }
                self.holds(index, func, id);
            }
        }
    }

    /// A runtime helper's arrays.
    fn helper(
        &mut self,
        host: &mut Host,
        (index, func): (usize, &Func),
        id: ValueId,
        name: &str,
        args: &[ValueId],
    ) {
        let answer = self.value(index, func, id);
        let Some((op, _)) = array_helpers::operation(name) else {
            // Each of these reads any kind of slot.
            let any = [VIEW, UNSET, "nts_array_join_any", "nts_array_to_string"].contains(&name)
                || asks_the_element(name)
                || is_a_hole_mark(name)
                || [super::holes::values::HAS_INDEX, super::holes::values::MADE].contains(&name);
            for &array in args {
                let node = self.value(index, func, array);
                if name == VIEW {
                    self.join(answer, node);
                } else if !any {
                    let why = || match name {
                        ORDERS => "a `sort` compares its elements".to_owned(),
                        PRESENT => {
                            "a `??` or a `?.` takes an element of it as never absent".to_owned()
                        }
                        _ => format!("`{name}` reads it"),
                    };
                    self.helper_holds(host, name, node, &func.value(array).ty, why);
                }
            }
            if !any {
                self.helper_holds(host, name, answer, &func.value(id).ty, || {
                    format!("`{name}` makes it")
                });
            }
            return;
        };
        let receiver = args
            .first()
            .and_then(|&array| self.value(index, func, array));
        match op {
            // A copy keeps its source's slots.
            ArrayOp::Slice | ArrayOp::Splice | ArrayOp::Fill | ArrayOp::Reverse => {
                self.join(receiver, answer);
            }
            ArrayOp::Concat | ArrayOp::Extend => {
                let other = args
                    .get(1)
                    .and_then(|&array| self.value(index, func, array));
                self.join(receiver, other);
                self.join(receiver, answer);
            }
            // The element, where it is itself an array.
            _ => {
                for &passed in args.iter().skip(1).chain([&id]) {
                    self.holds(index, func, passed);
                }
            }
        }
    }

    /// Whether a class with a narrow name holds values. One that a host reads
    /// keeps its slots whatever a `map` leaves it, and the `map` stops.
    fn wide(&mut self, node: Option<usize>) -> bool {
        node.is_some_and(|node| {
            let root = self.root(node);
            let class = &self.of_root[root];
            class.narrow && (class.values || class.holes && class.fixed.is_none())
        })
    }

    /// The results a `map` may leave a hole: those of a walk whose callback may
    /// make the array shorter, and those of a walk over an array of values that
    /// may have a hole. One of them makes the next, so until none is added.
    fn leave_holes(&mut self, program: &Program, walks: &Walks) {
        let made: Vec<(usize, ValueId)> = if walks.kept.is_empty() {
            Vec::new()
        } else {
            let funcs = program.funcs.iter().enumerate();
            funcs
                .flat_map(|(index, func)| holed(func).into_iter().map(move |id| (index, id)))
                .collect()
        };
        let node = |classes: &mut Self, function: usize, array: ValueId| {
            classes.value(function, &program.funcs[function], array)
        };
        let mut any_made = walks.made;
        loop {
            any_made = any_made
                || made.iter().any(|&(function, array)| {
                    let node = node(self, function, array);
                    self.wide(node)
                })
                || !walks.kept.is_empty() && self.wide_stores_make_holes(program);
            let mut added = false;
            for kept in &walks.kept {
                let receiver = node(self, kept.function, kept.receiver);
                let holds =
                    receiver.is_some_and(|root| !self.of_root[root].narrow) || self.wide(receiver);
                let left = receiver.is_some_and(|root| self.of_root[root].holes);
                if (kept.shortened || holds && (any_made || left))
                    && let Some(root) = node(self, kept.function, kept.result)
                    && !self.of_root[root].holes
                {
                    self.of_root[root].holes = true;
                    added = true;
                }
            }
            if !added {
                return;
            }
        }
    }

    fn wide_stores_make_holes(&mut self, program: &Program) -> bool {
        program.funcs.iter().enumerate().any(|(function, func)| {
            super::bounds::indexed_store_may_make_holes(func, |_, array| {
                let node = self.value(function, func, array);
                self.wide(node)
            })
        })
    }

    /// The views of a class whose slots something else has chosen.
    fn unhonoured(&mut self, program: &Program) -> Vec<Refused> {
        let mut refused = Vec::new();
        for (index, func) in program.funcs.iter().enumerate() {
            for (id, op) in live(func) {
                let Some((VIEW, args)) = external(op) else {
                    continue;
                };
                let Some(root) = self.value(index, func, id) else {
                    continue;
                };
                let root = self.root(root);
                let Some(why) = &self.of_root[root].fixed else {
                    continue;
                };
                refused.push(Refused {
                    function: func.name.clone(),
                    location: op.origin.location,
                    reason: format!(
                        "an array of {:?} where an array of {:?} is wanted, whose slots are not \
                         this program's to choose: {why}",
                        element(&func.value(args[0]).ty).unwrap_or(&HirType::Void),
                        element(&op.ty).unwrap_or(&HirType::Void),
                    ),
                });
                break;
            }
        }
        refused
    }
}

/// The places of a function's parameters and its result, with their types.
fn signature_places(index: usize, func: &Func) -> impl Iterator<Item = (Place, &HirType)> {
    func.params
        .iter()
        .enumerate()
        .map(move |(at, param)| (Place::Parameter(index, at), &param.ty))
        .chain([(Place::Result(index), &func.return_type)])
}

/// The functions something other than a direct call reaches, whose signature
/// is a contract with every other one in the same slot.
pub(super) fn tabled(program: &Program) -> FxHashSet<&str> {
    let mut names: FxHashSet<&str> = program
        .layouts
        .iter()
        .flat_map(|layout| layout.methods.values())
        .map(String::as_str)
        .collect();
    names.extend(program.receiving.values().map(String::as_str));
    names.extend(program.receiving.keys().map(String::as_str));
    names.extend(program.identity_projections.keys().map(String::as_str));
    names.extend(program.typed_signatures.iter().map(String::as_str));
    for (name, guarded) in &program.guarded_dispatch {
        names.extend([
            name.as_str(),
            guarded.original.as_str(),
            guarded.contract.as_str(),
        ]);
    }
    names.extend(
        program
            .funcs
            .iter()
            .filter(|func| func.abstract_declaration || func.frame.is_some())
            .map(|func| func.name.as_str()),
    );
    names
}

const VALUES: HirType = HirType::Erased;

fn array_of_values() -> HirType {
    HirType::Managed(ManagedType::Array(Box::new(VALUES)))
}

/// Give every class with two kinds of slot the one that holds both.
fn widen(program: &mut Program, classes: &mut Classes) {
    let bindings = FxHashMap::default();
    let held: FxHashSet<HirType> = classes
        .places
        .iter()
        .filter_map(|(place, &node)| match place {
            Place::Held(element) => Some((element.clone(), node)),
            _ => None,
        })
        .collect::<Vec<_>>()
        .into_iter()
        .filter(|(_, node)| classes.wide(Some(*node)))
        .map(|(element, _)| element)
        .collect();
    for layout in &mut program.layouts {
        for field in &mut layout.fields {
            retype_held(&mut field.ty, &held);
        }
    }
    for face in program.signature_faces.values_mut() {
        let params = face.params.iter_mut().filter_map(|part| part.ty.as_mut());
        for ty in params.chain(face.returns.as_mut()) {
            retype_held(ty, &held);
        }
    }
    for (index, global) in program.globals.iter_mut().enumerate() {
        let place = Place::Global(u32::try_from(index).expect("a program's globals fit a u32"));
        retype(&mut global.ty, classes, &place, &held);
    }
    for (index, func) in program.funcs.iter_mut().enumerate() {
        for (at, param) in func.params.iter_mut().enumerate() {
            retype(&mut param.ty, classes, &Place::Parameter(index, at), &held);
        }
        retype(&mut func.return_type, classes, &Place::Result(index), &held);
        if let Some(frame) = &mut func.frame {
            retype_held(&mut frame.yields, &held);
        }
        let narrow: Vec<Option<HirType>> = func
            .values
            .iter()
            .map(|op| element(&op.ty).cloned())
            .collect();
        for (at, op) in func.values.iter_mut().enumerate() {
            let id = ValueId(u32::try_from(at).expect("a function's values fit a u32"));
            retype(&mut op.ty, classes, &Place::Value(index, id), &held);
        }
        let holed = holed(func);
        Widened {
            func,
            narrow,
            holed,
            bindings: &bindings,
        }
        .rewrite();
    }
}

/// Hold a value in each module binding of a number or boolean that a claim is
/// stored in: `const value: number = values[0]` keeps what was read, as the
/// same declaration in a function does, and each read of it is a claim again.
///
/// A binding something outside the program reads keeps its type, and so does
/// one with a value from the start or one a `??` takes as never absent
/// ([`PRESENT`]): a store of a claim there tests the tag.
fn widen_bindings(program: &mut Program) {
    let mut fixed = program.external_globals();
    fixed.extend(program.funcs.iter().flat_map(|func| {
        live(func).filter_map(|(_, op)| match external(op) {
            Some((PRESENT, args)) => match func.value(args[0]).kind {
                OpKind::GlobalGet(global) => Some(global),
                _ => None,
            },
            _ => None,
        })
    }));
    loop {
        let stored: FxHashSet<u32> = program
            .funcs
            .iter()
            .flat_map(|func| live(func).map(move |(_, op)| (func, op)))
            .filter_map(|(func, op)| match op.kind {
                OpKind::GlobalSet { global, value } if claimed(func, value).is_some() => {
                    Some(global)
                }
                _ => None,
            })
            .filter(|at| {
                let global = &program.globals[*at as usize];
                global.deferred
                    && global.written.is_none()
                    && viewable(&global.ty, &HirType::Erased)
                    && !fixed.contains(at)
            })
            .collect();
        if stored.is_empty() {
            return;
        }
        let was: FxHashMap<u32, HirType> = stored
            .into_iter()
            .map(|at| {
                let ty = std::mem::replace(&mut program.globals[at as usize].ty, HirType::Erased);
                (at, ty)
            })
            .collect();
        for func in &mut program.funcs {
            let mut widened = Widened {
                func,
                narrow: Vec::new(),
                holed: FxHashSet::default(),
                bindings: &was,
            };
            widened.rewrite();
        }
    }
}

/// The erased read `value` claims a type of.
fn claimed(func: &Func, value: ValueId) -> Option<ValueId> {
    match func.value(value).kind {
        OpKind::Unerase { value: read, .. } if super::claims::is_claim(&func.value(value).kind) => {
            Some(read)
        }
        _ => None,
    }
}

/// `ty` at a place of its own: the array itself by its class, and any array
/// inside it by what is held.
fn retype(ty: &mut HirType, classes: &mut Classes, place: &Place, held: &FxHashSet<HirType>) {
    if element(ty).is_some() {
        let node = classes.places.get(place).copied();
        if classes.wide(node) {
            *ty = array_of_values();
        }
        return;
    }
    match ty {
        HirType::PossiblyUndefined(inner) => retype_held(inner, held),
        HirType::Managed(managed) => retype_inside(managed, held),
        _ => {}
    }
}

fn retype_held(ty: &mut HirType, held: &FxHashSet<HirType>) {
    if let Some(element) = element(ty) {
        if held.contains(element) {
            *ty = array_of_values();
        }
        return;
    }
    match ty {
        HirType::PossiblyUndefined(inner) => retype_held(inner, held),
        HirType::Managed(managed) => retype_inside(managed, held),
        _ => {}
    }
}

fn retype_inside(managed: &mut ManagedType, held: &FxHashSet<HirType>) {
    match managed {
        ManagedType::Array(inner) | ManagedType::Promise(inner) | ManagedType::Set(inner) => {
            retype_held(inner, held);
        }
        ManagedType::Map(key, value) | ManagedType::Table(key, value) => {
            retype_held(key, held);
            retype_held(value, held);
        }
        ManagedType::String
        | ManagedType::BoxedBigInt
        | ManagedType::Object(_)
        | ManagedType::Identity
        | ManagedType::Template
        | ManagedType::Date
        | ManagedType::RegExp
        | ManagedType::Region
        | ManagedType::Buffer
        | ManagedType::View(_)
        | ManagedType::AnyView
        | ManagedType::DataView
        | ManagedType::Symbol => {}
    }
}

/// The arrays `new Array(n)` allocates, but for `new Array(n).fill(v)`: there
/// the first operation to read the array writes every slot.
fn holed(func: &Func) -> FxHashSet<ValueId> {
    let mut holed = FxHashSet::default();
    for block in &func.blocks {
        for (at, &id) in block.ops.iter().enumerate() {
            let OpKind::ArrayNew {
                fill: ArrayFill::Holes,
                ..
            } = func.value(id).kind
            else {
                continue;
            };
            let first = block.ops[at + 1..]
                .iter()
                .map(|&op| func.value(op))
                .find(|op| verify::reads(&op.kind).contains(id));
            let filled = first.and_then(external).is_some_and(|(name, args)| {
                args[0] == id && matches!(array_helpers::operation(name), Some((ArrayOp::Fill, _)))
            });
            if !filled {
                holed.insert(id);
            }
        }
    }
    holed
}

/// A function whose array types are chosen, with the element each value's type
/// named before.
struct Widened<'a> {
    func: &'a mut Func,
    narrow: Vec<Option<HirType>>,
    /// The arrays `new Array(n)` allocates that nothing fills at once.
    holed: FxHashSet<ValueId>,
    /// The module bindings that hold values now, with what each held before.
    bindings: &'a FxHashMap<u32, HirType>,
}

impl Widened<'_> {
    /// The element type `array` was written with, where its slots now hold
    /// values and did not.
    fn was(&self, array: ValueId) -> Option<HirType> {
        let was = self.narrow.get(array.0 as usize)?.as_ref()?;
        let now = element(&self.func.value(array).ty)?;
        (was != now).then(|| was.clone())
    }

    fn rewrite(&mut self) {
        let mut claims: FxHashMap<ValueId, ValueId> = FxHashMap::default();
        for block in 0..self.func.blocks.len() {
            let ops = std::mem::take(&mut self.func.blocks[block].ops);
            let mut placed = Vec::with_capacity(ops.len());
            for id in ops {
                self.operation(id, &mut placed, &mut claims);
            }
            self.func.blocks[block].ops = placed;
        }
        if claims.is_empty() {
            return;
        }
        // A claim's own read, and the marks that ask about the element itself,
        // keep the read.
        let of = |value: ValueId| claims.get(&value).copied().unwrap_or(value);
        let reads: FxHashSet<ValueId> = claims.values().copied().collect();
        for block in 0..self.func.blocks.len() {
            for id in self.func.blocks[block].ops.clone() {
                // A widened binding stores what was read as well.
                let keeps = match self.func.value(id).kind {
                    OpKind::GlobalSet { global, .. } => self.bindings.contains_key(&global),
                    _ => external(self.func.value(id))
                        .is_some_and(|(name, _)| asks_the_element(name)),
                };
                if !keeps && !reads.contains(&id) {
                    super::simplify::substitute(&mut self.func.values[id.0 as usize].kind, of);
                }
            }
            super::simplify::substitute_terminator(&mut self.func.blocks[block].terminator, of);
        }
    }

    fn push(&mut self, placed: &mut Vec<ValueId>, op: Op) -> ValueId {
        let id = ValueId(u32::try_from(self.func.values.len()).expect("HIR value limit"));
        self.func.values.push(op);
        placed.push(id);
        id
    }

    /// `value` as a slot now holds it.
    fn erased(&mut self, placed: &mut Vec<ValueId>, value: ValueId) -> ValueId {
        if self.func.value(value).ty == HirType::Erased {
            return value;
        }
        let origin = self.func.value(value).origin.clone();
        self.push(
            placed,
            Op {
                kind: OpKind::Erase {
                    value,
                    absent: Absent::Impossible,
                    slots: Absent::Impossible,
                },
                ty: HirType::Erased,
                origin,
            },
        )
    }

    /// The read `id`, which now answers a value, followed by the claim that it
    /// is still a `ty`.
    fn claimed(
        &mut self,
        id: ValueId,
        ty: HirType,
        placed: &mut Vec<ValueId>,
        claims: &mut FxHashMap<ValueId, ValueId>,
    ) {
        let read = &mut self.func.values[id.0 as usize];
        read.ty = HirType::Erased;
        let origin = read.origin.clone();
        placed.push(id);
        let claim = self.push(
            placed,
            Op {
                kind: OpKind::claimed_unerase(id),
                ty,
                origin,
            },
        );
        claims.insert(id, claim);
    }

    fn operation(
        &mut self,
        id: ValueId,
        placed: &mut Vec<ValueId>,
        claims: &mut FxHashMap<ValueId, ValueId>,
    ) {
        match self.func.value(id).kind.clone() {
            // Its slots can say now that they are holes.
            OpKind::ArrayNew { .. } if self.holed.contains(&id) && self.was(id).is_some() => {
                placed.push(id);
                let origin = self.func.value(id).origin.clone();
                self.push(
                    placed,
                    Op {
                        kind: OpKind::Call {
                            callee: Callee::External(super::holes::values::MADE.to_owned()),
                            args: vec![id],
                            frame: None,
                        },
                        ty: HirType::Void,
                        origin,
                    },
                );
                return;
            }
            OpKind::GlobalGet(global) => {
                if let Some(was) = self.bindings.get(&global) {
                    return self.claimed(id, was.clone(), placed, claims);
                }
            }
            OpKind::GlobalSet { global, value } if self.bindings.contains_key(&global) => {
                // What was read, and not the claim about it.
                let value = match claimed(self.func, value) {
                    Some(read) => read,
                    None => self.erased(placed, value),
                };
                self.func.values[id.0 as usize].kind = OpKind::GlobalSet { global, value };
            }
            OpKind::ArrayGet { array, .. } => {
                if let Some(was) = self.was(array) {
                    return self.claimed(id, was, placed, claims);
                }
            }
            OpKind::ArraySet {
                array,
                index,
                value,
                checked,
            } => {
                if self.was(array).is_some() {
                    let value = self.erased(placed, value);
                    self.func.values[id.0 as usize].kind = OpKind::ArraySet {
                        array,
                        index,
                        value,
                        checked,
                    };
                }
            }
            OpKind::Call {
                callee: Callee::External(name),
                mut args,
                frame,
            } => {
                let was = args.first().and_then(|&array| self.was(array));
                if let (Some(was), Some((op, _))) = (was, array_helpers::operation(&name)) {
                    if matches!(
                        op,
                        ArrayOp::Push
                            | ArrayOp::Unshift
                            | ArrayOp::IndexOf
                            | ArrayOp::LastIndexOf
                            | ArrayOp::Includes
                            | ArrayOp::Fill
                    ) {
                        args[1] = self.erased(placed, args[1]);
                    }
                    let helper = array_helpers::helper(op, Slots::Values)
                        .expect("a value array has every operation a number array has");
                    self.func.values[id.0 as usize].kind = OpKind::Call {
                        callee: Callee::External(helper.to_owned()),
                        args,
                        frame,
                    };
                    let answers = matches!(op, ArrayOp::Pop | ArrayOp::Shift | ArrayOp::At);
                    if answers && self.func.value(id).ty == was {
                        return self.claimed(id, was, placed, claims);
                    }
                }
            }
            _ => {}
        }
        placed.push(id);
    }
}

/// Drop the lowering's marks: a view is its argument, `typeof` of an element
/// is its type's name or its tag's, and an array that is no array of values has
/// no hole for a walk to pass over.
fn fold_marks(func: &mut Func) {
    let mut aliases: FxHashMap<ValueId, ValueId> = FxHashMap::default();
    for block in 0..func.blocks.len() {
        let ops = std::mem::take(&mut func.blocks[block].ops);
        let mut placed = Vec::with_capacity(ops.len());
        for id in ops {
            match external(func.value(id)) {
                Some((VIEW, args)) => {
                    let source = args[0];
                    aliases.insert(id, aliases.get(&source).copied().unwrap_or(source));
                }
                Some((TYPEOF, args)) => {
                    let read = args[0];
                    element_typeof(func, id, read, &mut placed);
                }
                Some((TRUTHY, args)) => {
                    let operand = args[0];
                    if func.value(operand).ty == HirType::Bool {
                        aliases.insert(id, operand);
                    } else {
                        func.values[id.0 as usize].kind = OpKind::Unary {
                            op: UnOp::Truthy,
                            operand,
                        };
                        placed.push(id);
                    }
                }
                Some((ORDERS | PRESENT, _)) => {}
                Some((name, args)) if let Some(test) = AbsenceTest::named(name) => {
                    let read = args[0];
                    element_absence(func, id, read, test, &mut placed);
                }
                Some((name, args))
                    if is_a_hole_mark(name) && func.value(args[0]).ty != array_of_values() =>
                {
                    if name == super::holes::values::AT {
                        func.values[id.0 as usize].kind = OpKind::ConstBool(false);
                        placed.push(id);
                    } else if name == super::holes::values::FROM {
                        // The first element is the one it asks from.
                        aliases.insert(id, args[1]);
                    }
                }
                _ => placed.push(id),
            }
        }
        func.blocks[block].ops = placed;
    }
    if aliases.is_empty() {
        return;
    }
    let of = |mut value: ValueId| {
        while let Some(&source) = aliases.get(&value) {
            value = source;
        }
        value
    };
    for block in 0..func.blocks.len() {
        for id in func.blocks[block].ops.clone() {
            super::simplify::substitute(&mut func.values[id.0 as usize].kind, of);
        }
        super::simplify::substitute_terminator(&mut func.blocks[block].terminator, of);
    }
}

/// The marks a walk or a copy carries for an array that may hold a hole, as
/// only an array of values does.
fn is_a_hole_mark(name: &str) -> bool {
    use super::holes::values::{AT, CHECKED, DENSE, FILLED, FROM, KEPT, PUT};
    [AT, CHECKED, DENSE, FILLED, FROM, KEPT, PUT].contains(&name)
}

fn element_absence(
    func: &mut Func,
    id: ValueId,
    read: ValueId,
    test: AbsenceTest,
    placed: &mut Vec<ValueId>,
) {
    if func.value(read).ty != HirType::Erased {
        func.values[id.0 as usize].kind = OpKind::ConstBool(test.negated);
        placed.push(id);
        return;
    }
    let origin = func.value(id).origin.clone();
    let mut push = |kind: OpKind, ty: HirType| {
        let at = ValueId(u32::try_from(func.values.len()).expect("HIR value limit"));
        func.values.push(Op {
            kind,
            ty,
            origin: origin.clone(),
        });
        placed.push(at);
        at
    };
    let unsigned = HirType::Int {
        bits: 32,
        signed: false,
    };
    let (op, both) = if test.negated {
        (BinOp::Ne, BinOp::BitAnd)
    } else {
        (BinOp::Eq, BinOp::BitOr)
    };
    let tag = push(OpKind::TagOf { value: read }, unsigned.clone());
    let mut against = |wanted: u32| {
        let rhs = push(OpKind::ConstInt(i128::from(wanted)), unsigned.clone());
        OpKind::Binary { op, lhs: tag, rhs }
    };
    let kind = match (test.undefined, test.null) {
        (true, true) => {
            let undefined = against(tags::UNDEFINED);
            let null = against(tags::NULL);
            OpKind::Binary {
                op: both,
                lhs: push(undefined, HirType::Bool),
                rhs: push(null, HirType::Bool),
            }
        }
        (true, false) => against(tags::UNDEFINED),
        (false, _) => against(tags::NULL),
    };
    func.values[id.0 as usize].kind = kind;
    placed.push(id);
}

fn element_typeof(func: &mut Func, id: ValueId, read: ValueId, placed: &mut Vec<ValueId>) {
    let ty = func.value(read).ty.clone();
    let spelled = super::claims::claimed_tag(&ty).and_then(tags::spelling);
    if let Some(spelling) = spelled {
        func.values[id.0 as usize].kind = OpKind::ConstString(spelling.to_owned().into());
        placed.push(id);
        return;
    }
    let origin = func.value(id).origin.clone();
    let tag = ValueId(u32::try_from(func.values.len()).expect("HIR value limit"));
    func.values.push(Op {
        kind: OpKind::TagOf { value: read },
        ty: HirType::Int {
            bits: 32,
            signed: false,
        },
        origin,
    });
    placed.push(tag);
    func.values[id.0 as usize].kind = OpKind::Call {
        callee: Callee::External("nts_tag_name".to_owned()),
        args: vec![tag],
        frame: None,
    };
    placed.push(id);
}
