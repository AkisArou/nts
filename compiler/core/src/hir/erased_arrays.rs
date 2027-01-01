//! Which arrays can arrive where one is read out of an erased value.
//!
//! An `unknown` can hold an array of any kind of slot, and `v as string[]` says
//! which without looking. An array of tagged values read as one of strings is
//! a pointer read out of a tag, so an [`OpKind::Unerase`] to an array needs one
//! of two things: a proof that every array which can arrive has the slots the
//! type names, or a check of the one that did ([`Licence::Slots`]).
//!
//! [`Flow`] follows erased values over the whole program: each value,
//! parameter, result and module binding is a place, and an edge joins the
//! place a value leaves to the one it reaches. Everything this does not follow
//! (a field, a table's entry, an element, a promise, a call through a table or
//! a closure) is one place, the pool: what goes into any of them may come out of
//! any other. Two questions are asked of the same graph, each a small set kept
//! per place and grown to a fixpoint, so the cost is the edges times the few
//! element kinds a program erases:
//!
//! - which kinds of array can be here ([`Flow::arrivals`]), and
//! - which array types what is here may be read as ([`Flow::readers`]).
//!
//! The pool mixes what the program keeps apart: a `number[] | null` in one
//! class and a `string[] | null` in another. Their types say which is where, and
//! only a conversion nobody checked can make one false, so a read is asked about
//! where the source has such a conversion to its type ([`ClaimedArrays`]).
//!
//! A name is only held to its type where something reads or writes a slot
//! through it. An array whose length alone is asked, or that is handed to a
//! function which asks no more ([`Needs`]), keeps whatever slots it has, and is
//! followed on from there ([`Flow::follow_unchecked`]).

use std::collections::VecDeque;

use rustc_hash::{FxHashMap, FxHashSet};

use super::backend::Backend;
use super::runtime::ErasedArrays;
use super::{
    Absent, Callee, Func, HirType, Licence, ManagedType, Op, OpKind, Program, Terminator, TypeId,
    ValueId, is_tuple_layout_name, runtime, tags, verify,
};

/// A set of [`Kinds`], one bit each.
pub(super) type Set = u64;

/// Something the program did not make, or one kind more than a set has room
/// for: it may be any array.
const ANY: Set = 1 << 63;
/// Something managed that is no array: an object, a table, a string.
const NO_ARRAY: Set = 1 << 61;
/// Of [`Flow::readers`]: something reads the array's slots by its descriptor,
/// whatever they are, and answers `undefined` for one with nothing in it.
pub(super) const BY_DESCRIPTOR: Set = 1 << 62;
/// Of [`Flow::readers`] too, what a null slot means to a reader of references:
/// nothing (a `string[]`), `undefined` or `null`.
const NEVER_NULL: Set = 1 << 60;
const NULL_IS_UNDEFINED: Set = 1 << 59;
const NULL_IS_NULL: Set = 1 << 58;
/// Of [`Flow::arrivals`]: an `any[]` that may be built as its reader's kind.
pub(super) const BUILT: Set = 1 << 57;
const ROOM: usize = 57;

/// What a null slot means to every reader in `readers`, or `None` where two
/// of them differ.
pub(super) fn null_slot(readers: Set) -> Option<Absent> {
    match readers & (NEVER_NULL | NULL_IS_UNDEFINED | NULL_IS_NULL) {
        NULL_IS_UNDEFINED => Some(Absent::Undefined),
        NULL_IS_NULL => Some(Absent::Null),
        0 | NEVER_NULL => Some(Absent::Impossible),
        _ => None,
    }
}

/// The arrays a read of may find another kind of: those some conversion of the
/// source gave to an array nobody looked at.
#[derive(Debug, Clone, Default)]
pub enum ClaimedArrays {
    /// Any may be, which holds of a program nothing was asked of.
    #[default]
    Every,
    /// Those with these elements.
    Of(Vec<HirType>),
}

impl ClaimedArrays {
    /// Whether a read of an array of `element` may find another kind. What an
    /// `unknown[]` holds was never said, so it is always asked.
    pub(super) fn cover(&self, element: &HirType) -> bool {
        match self {
            Self::Every => true,
            Self::Of(claimed) => {
                *element == HirType::Erased || claimed.iter().any(|one| same_slots(one, element))
            }
        }
    }
}

/// The element types a set speaks of, numbered.
#[derive(Default)]
pub(super) struct Kinds {
    types: Vec<HirType>,
    numbers: FxHashMap<HirType, usize>,
}

impl Kinds {
    pub(super) fn bit(&mut self, element: &HirType) -> Set {
        let at = self.numbers.get(element).copied().unwrap_or_else(|| {
            let next = self.types.len();
            self.types.push(element.clone());
            self.numbers.insert(element.clone(), next);
            next
        });
        if at < ROOM { 1 << at } else { ANY }
    }

    /// The types in `set`, and whether they are all of it.
    pub(super) fn of(&self, set: Set) -> (Vec<&HirType>, bool) {
        let known = self.types.iter().take(ROOM).enumerate();
        let types = known
            .filter(|(at, _)| set & (1 << at) != 0)
            .map(|(_, ty)| ty)
            .collect();
        (types, set & ANY == 0)
    }
}

/// What an array's slots are, as deep as arrays go: every reference is the same
/// pointer, of one of three [`family`]s, but the slots of a row are its own.
fn storage(element: &HirType) -> HirType {
    let HirType::Managed(managed) = element else {
        return element.clone();
    };
    HirType::Managed(match managed {
        ManagedType::Array(row) => ManagedType::Array(Box::new(storage(row))),
        _ => match family(managed) {
            tags::STRING => ManagedType::String,
            tags::SYMBOL => ManagedType::Symbol,
            _ => ManagedType::Object(TypeId(0)),
        },
    })
}

/// What an array of references holds, as far as its first element can be asked:
/// strings ([`tags::STRING`]), symbols ([`tags::SYMBOL`]) or anything else
/// ([`tags::OBJECT`]).
#[must_use]
pub fn family(reference: &ManagedType) -> u32 {
    match reference {
        ManagedType::String => tags::STRING,
        ManagedType::Symbol => tags::SYMBOL,
        _ => tags::OBJECT,
    }
}

/// Whether arrays of these two have one kind of slot, whatever their rows hold.
pub(super) fn same_slots(one: &HirType, other: &HirType) -> bool {
    match (one, other) {
        (HirType::Managed(one), HirType::Managed(other)) => family(one) == family(other),
        _ => one == other,
    }
}

/// The element type of an array, one that may be absent included.
pub(super) fn array_element(ty: &HirType) -> Option<&HirType> {
    match ty {
        HirType::Managed(ManagedType::Array(element)) => Some(element),
        HirType::PossiblyUndefined(inner) => array_element(inner),
        _ => None,
    }
}

/// The helpers that ask an erased value something without keeping it or
/// handing it on.
fn only_asks(name: &str) -> bool {
    name.starts_with("nts_is_")
        || name.starts_with("nts_value_to_")
        || matches!(
            name,
            "nts_array_length" | "nts_array_element" | "nts_array_at_element" | "nts_tag_name"
        )
}

/// The helpers that read the slots of an array inside an erased value.
fn reads_slots(name: &str) -> bool {
    name.starts_with("nts_value_to_") || name.starts_with("nts_array_")
}

/// The places an erased value can be, and the edges between them.
pub(super) struct Flow {
    /// Where each function's places start: its result, its parameters, its
    /// values.
    functions: Vec<usize>,
    params: Vec<usize>,
    globals: usize,
    pool: usize,
    /// Each edge's two ends, and where each place's edges start once sorted.
    edges: Vec<(u32, u32)>,
    /// Arrays a host may hand the program arrive here.
    supplied: Vec<usize>,
    pub(super) kinds: Kinds,
}

impl Flow {
    pub(super) fn of(program: &Program) -> Self {
        let mut functions = Vec::with_capacity(program.funcs.len());
        let mut next = 0;
        for func in &program.funcs {
            functions.push(next);
            next += 1 + func.params.len() + func.values.len();
        }
        let mut flow = Self {
            functions,
            params: program.funcs.iter().map(|func| func.params.len()).collect(),
            globals: next,
            pool: next + program.globals.len(),
            edges: Vec::new(),
            supplied: Vec::new(),
            kinds: Kinds::default(),
        };
        let names: FxHashMap<&str, usize> = program
            .funcs
            .iter()
            .enumerate()
            .map(|(index, func)| (func.name.as_str(), index))
            .collect();
        let tabled = super::widened_arrays::tabled(program);
        for (index, func) in program.funcs.iter().enumerate() {
            flow.signature(index, func, tabled.contains(func.name.as_str()));
            flow.edges_of_blocks(index, func);
            for (at, op) in func.values.iter().enumerate() {
                if let (OpKind::Param(param), HirType::Erased) = (&op.kind, &op.ty) {
                    let param = flow.param(index, *param as usize);
                    flow.edge(param, flow.functions[index] + 1 + func.params.len() + at);
                }
            }
            for (id, op) in super::widened_arrays::live(func) {
                flow.operation(program, &names, (index, func), id, op);
            }
        }
        flow
    }

    fn places(&self) -> usize {
        self.pool + 1
    }

    fn result(&self, function: usize) -> usize {
        self.functions[function]
    }

    fn param(&self, function: usize, at: usize) -> usize {
        self.functions[function] + 1 + at
    }

    pub(super) fn value(&self, function: usize, value: ValueId) -> usize {
        self.functions[function] + 1 + self.params[function] + value.0 as usize
    }

    fn edge(&mut self, from: usize, to: usize) {
        let end = |place: usize| u32::try_from(place).expect("a program's places fit a u32");
        self.edges.push((end(from), end(to)));
    }

    fn signature(&mut self, index: usize, func: &Func, tabled: bool) {
        for (at, param) in func.params.iter().enumerate() {
            if param.ty != HirType::Erased {
                continue;
            }
            let place = self.param(index, at);
            if tabled {
                self.edge(self.pool, place);
            }
            if func.exported {
                self.supplied.push(place);
            }
        }
        if func.return_type == HirType::Erased && (tabled || func.exported) {
            self.edge(self.result(index), self.pool);
        }
    }

    fn edges_of_blocks(&mut self, index: usize, func: &Func) {
        let mut pass = |target: super::BlockId, args: &[ValueId]| {
            for (&param, &arg) in func.blocks[target.0 as usize].params.iter().zip(args) {
                if func.value(arg).ty == HirType::Erased {
                    self.edge(self.value(index, arg), self.value(index, param));
                }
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
        // An async function's result is a promise, and what it returns is what
        // that promise holds.
        let result = if func.return_type == HirType::Erased {
            self.result(index)
        } else {
            self.pool
        };
        for block in &func.blocks {
            if let Terminator::Return(Some(value)) = block.terminator
                && func.value(value).ty == HirType::Erased
            {
                self.edge(self.value(index, value), result);
            }
        }
    }

    fn operation(
        &mut self,
        program: &Program,
        names: &FxHashMap<&str, usize>,
        (index, func): (usize, &Func),
        id: ValueId,
        op: &Op,
    ) {
        let erased = |value: ValueId| func.value(value).ty == HirType::Erased;
        let here = self.value(index, id);
        match &op.kind {
            // What an erase puts here is a source of its own, and the rest ask.
            OpKind::Erase { .. }
            | OpKind::Unerase { .. }
            | OpKind::TagOf { .. }
            | OpKind::InstanceOf { .. }
            | OpKind::Length(_)
            | OpKind::Unary { .. }
            | OpKind::Binary { .. }
            | OpKind::Retain(_)
            | OpKind::Release(_)
            | OpKind::Param(_)
            | OpKind::BlockParam(_)
            | OpKind::ConstNull
            | OpKind::ConstUndefined => {}
            OpKind::GlobalGet(global) => {
                if op.ty == HirType::Erased {
                    self.edge(self.globals + *global as usize, here);
                }
            }
            OpKind::GlobalSet { global, value } => {
                if erased(*value) {
                    self.edge(self.value(index, *value), self.globals + *global as usize);
                }
            }
            OpKind::Call {
                callee: Callee::Direct(name),
                args,
                ..
            } if names.contains_key(name.as_str()) => {
                let target = names[name.as_str()];
                for (at, &arg) in args.iter().enumerate() {
                    if erased(arg) && at < program.funcs[target].params.len() {
                        self.edge(self.value(index, arg), self.param(target, at));
                    }
                }
                if op.ty == HirType::Erased {
                    self.edge(self.result(target), here);
                }
            }
            kind => {
                let external = match kind {
                    OpKind::Call {
                        callee: Callee::External(name),
                        ..
                    } => Some(name.as_str()),
                    _ => None,
                };
                if !external.is_some_and(only_asks) {
                    for value in verify::reads(kind).to_vec() {
                        if erased(value) {
                            self.edge(self.value(index, value), self.pool);
                        }
                    }
                }
                // A rejection reaches its handler from here, reason included.
                if let OpKind::Await {
                    rejects_to: Some(rejection),
                    ..
                } = kind
                {
                    for &param in &func.blocks[rejection.handler.0 as usize].params {
                        if erased(param) {
                            self.edge(self.pool, self.value(index, param));
                        }
                    }
                }
                if op.ty == HirType::Erased {
                    self.edge(self.pool, here);
                }
            }
        }
    }

    /// The kinds of array that can be at each place.
    pub(super) fn arrivals(&mut self, program: &Program) -> Vec<Set> {
        self.arrivals_with(program, &FxHashSet::default())
    }

    /// [`Self::arrivals`], where the arrays erased at the places `built` are
    /// [`BUILT`] and no kind of their own.
    pub(super) fn arrivals_with(
        &mut self,
        program: &Program,
        built: &FxHashSet<usize>,
    ) -> Vec<Set> {
        let mut sets = vec![0; self.places()];
        for &place in &self.supplied {
            sets[place] |= ANY;
        }
        for (index, func) in program.funcs.iter().enumerate() {
            for (id, op) in super::widened_arrays::live(func) {
                if op.ty != HirType::Erased {
                    continue;
                }
                let (mut here, handed_on) = match &op.kind {
                    OpKind::Erase { .. } => (0, true),
                    // The callee's own erasures say what it answers.
                    OpKind::Call {
                        callee: Callee::Direct(_) | Callee::Closure { .. } | Callee::Virtual { .. },
                        ..
                    } => continue,
                    kind => self.made(kind),
                };
                let chosen = built.contains(&self.value(index, id));
                if chosen {
                    here |= BUILT;
                }
                for value in verify::reads(&op.kind).to_vec() {
                    let ty = &func.value(value).ty;
                    let inside = self.inside(ty);
                    sets[self.pool] |= inside;
                    // What an erase puts here is the array and not its rows.
                    if !matches!(op.kind, OpKind::Erase { .. }) {
                        here |= inside;
                    }
                    if handed_on && !chosen {
                        here |= self.itself(program, ty);
                    }
                }
                sets[self.value(index, id)] |= here;
            }
        }
        self.grow(&mut sets, false);
        sets
    }

    /// What a value of type `ty` is, erased.
    fn itself(&mut self, program: &Program, ty: &HirType) -> Set {
        if let Some(element) = array_element(ty) {
            return self.kinds.bit(&storage(element));
        }
        match ty {
            // A string array of its own class, which a claim may not write to.
            HirType::Managed(ManagedType::Template) => {
                self.kinds.bit(&HirType::Managed(ManagedType::String))
            }
            // An array to the program and a struct here.
            HirType::Managed(ManagedType::Object(id))
                if program
                    .layout(*id)
                    .is_some_and(|layout| is_tuple_layout_name(&layout.name)) =>
            {
                ANY
            }
            HirType::Managed(_) => NO_ARRAY,
            _ => 0,
        }
    }

    /// The arrays inside one of `ty` that the runtime can hand back erased with
    /// no operation here naming their type: a row, and what a promise holds.
    /// What a table or a set holds was erased on its way in.
    fn inside(&mut self, ty: &HirType) -> Set {
        let mut set = 0;
        let mut at = ty;
        while let HirType::Managed(ManagedType::Array(inner) | ManagedType::Promise(inner)) = at {
            if let Some(element) = array_element(inner) {
                set |= self.kinds.bit(&storage(element));
            }
            at = inner;
        }
        set
    }

    /// The arrays `kind` can answer that the program erased nowhere, and
    /// whether it may answer an array it is handed.
    fn made(&mut self, kind: &OpKind) -> (Set, bool) {
        match kind {
            OpKind::Call {
                callee: Callee::External(name),
                ..
            } => match runtime::erased_arrays(name) {
                Some(ErasedArrays::NeverMakes) => (0, false),
                Some(ErasedArrays::MayMake)
                    if name != "nts_winrt_unbox" && name != "nts_value_of_handle" =>
                {
                    // `Promise.all`'s results, which the runtime makes tagged.
                    (self.kinds.bit(&HirType::Erased), true)
                }
                _ => (ANY, true),
            },
            OpKind::Call {
                callee: Callee::Native(_),
                ..
            }
            | OpKind::NativeLoad { .. } => (ANY, true),
            _ => (0, false),
        }
    }

    /// The element types an array at each place may be read as: each
    /// [`OpKind::Unerase`]'s own, and [`BY_DESCRIPTOR`].
    pub(super) fn readers(&mut self, program: &Program) -> Vec<Set> {
        let mut sets = vec![0; self.places()];
        sets[self.pool] |= BY_DESCRIPTOR;
        for (index, func) in program.funcs.iter().enumerate() {
            for (_, op) in super::widened_arrays::live(func) {
                match &op.kind {
                    OpKind::Unerase { value, slots, .. } => {
                        if let Some(element) = array_element(&op.ty) {
                            let null = match slots {
                                Absent::Impossible => NEVER_NULL,
                                Absent::Undefined => NULL_IS_UNDEFINED,
                                Absent::Null => NULL_IS_NULL,
                            };
                            sets[self.value(index, *value)] |= self.kinds.bit(element) | null;
                        }
                    }
                    OpKind::Call {
                        callee: Callee::External(name),
                        args,
                        ..
                    } if reads_slots(name) => {
                        for &arg in args {
                            if func.value(arg).ty == HirType::Erased {
                                sets[self.value(index, arg)] |= BY_DESCRIPTOR;
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        self.grow(&mut sets, true);
        sets
    }

    /// Grow each place's set by what its edges bring, until none grows.
    fn grow(&mut self, sets: &mut [Set], backward: bool) {
        let filled = (0..sets.len()).filter(|&at| sets[at] != 0).collect();
        self.grow_from(sets, filled, backward);
    }

    /// [`Self::grow`], where only the sets of the places `waiting` are new.
    pub(super) fn grow_from(
        &mut self,
        sets: &mut [Set],
        mut waiting: VecDeque<usize>,
        backward: bool,
    ) {
        let ends = |&(from, to): &(u32, u32)| if backward { (to, from) } else { (from, to) };
        self.edges.sort_unstable_by_key(ends);
        self.edges.dedup();
        let mut starts = vec![0_usize; sets.len() + 1];
        for edge in &self.edges {
            starts[ends(edge).0 as usize + 1] += 1;
        }
        for at in 1..starts.len() {
            starts[at] += starts[at - 1];
        }
        let mut queued = vec![false; sets.len()];
        for &place in &waiting {
            queued[place] = true;
        }
        while let Some(place) = waiting.pop_front() {
            queued[place] = false;
            for edge in &self.edges[starts[place]..starts[place + 1]] {
                let to = ends(edge).1 as usize;
                if sets[to] | sets[place] != sets[to] {
                    sets[to] |= sets[place];
                    if !queued[to] {
                        queued[to] = true;
                        waiting.push_back(to);
                    }
                }
            }
        }
    }
}

/// The parameters of each function whose slots something reads: `r` of
/// `len(r: unknown[])`, which asks its length, is not one. An array of any kind
/// may be handed to a name that needs none.
pub(super) struct Needs {
    names: FxHashMap<String, usize>,
    slots: FxHashMap<u32, Vec<usize>>,
    params: Vec<Vec<bool>>,
}

impl Needs {
    pub(super) fn of(program: &Program) -> Self {
        Self::beside(program, &FxHashSet::default())
    }

    /// The same, where each parameter of `asked` (a function and a position) is
    /// asked by its own function, so that what hands it over need not.
    pub(super) fn beside(program: &Program, asked: &FxHashSet<(usize, usize)>) -> Self {
        let funcs = program.funcs.iter().enumerate();
        let mut needs = Self {
            names: funcs
                .map(|(index, func)| (func.name.as_str().to_owned(), index))
                .collect(),
            slots: program.slot_targets(),
            params: program
                .funcs
                .iter()
                .map(|func| vec![false; func.params.len()])
                .collect(),
        };
        // From none, until no function adds one: what recursion hands itself
        // is only a use where something else is.
        loop {
            let mut found = Vec::new();
            for (index, func) in program.funcs.iter().enumerate() {
                let param = |value: ValueId| match func.value(value).kind {
                    OpKind::Param(at) if array_element(&func.value(value).ty).is_some() => {
                        Some(at as usize)
                    }
                    _ => None,
                };
                each_use(func, |value, used| {
                    if let Some(at) = param(value)
                        && !needs.params[index][at]
                        && !asked.contains(&(index, at))
                        && used.is_none_or(|kind| needs.takes(kind, value) == Takes::Slots)
                    {
                        found.push((index, at));
                    }
                });
            }
            if found.is_empty() {
                return needs;
            }
            for (index, at) in found {
                needs.params[index][at] = true;
            }
        }
    }

    /// How an operation takes the array `value` it reads.
    pub(super) fn takes(&self, kind: &OpKind, value: ValueId) -> Takes {
        match kind {
            OpKind::Length(_) => Takes::Length,
            OpKind::Erase { .. } => Takes::Erased,
            OpKind::Binary { .. } | OpKind::Unary { .. } => Takes::Identity,
            OpKind::Retain(_) | OpKind::Release(_) => Takes::Nothing,
            OpKind::Call {
                callee: Callee::External(name),
                ..
            } if matches!(
                name.as_str(),
                "nts_array_join_any" | "nts_array_to_string" | "nts_array_set_length_any"
            ) =>
            {
                Takes::Descriptor
            }
            OpKind::Call { callee, args, .. } if self.hands_over(callee, args, value) => {
                Takes::Handed
            }
            _ => Takes::Slots,
        }
    }

    fn targets(&self, callee: &Callee) -> &[usize] {
        match callee {
            Callee::Direct(name) => self.names.get(name).map_or(&[], std::slice::from_ref),
            Callee::Closure { slot } => self.slots.get(slot).map_or(&[], Vec::as_slice),
            Callee::Virtual { .. } | Callee::External(_) | Callee::Native(_) => &[],
        }
    }

    fn hands_over(&self, callee: &Callee, args: &[ValueId], value: ValueId) -> bool {
        let targets = self.targets(callee);
        !targets.is_empty()
            && targets.iter().all(|&target| {
                args.iter()
                    .enumerate()
                    .all(|(at, &arg)| arg != value || self.params[target].get(at) == Some(&false))
            })
    }
}

/// How a use of an array takes it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Takes {
    Nothing,
    Length,
    /// Its identity is compared, or whether there is one is asked.
    Identity,
    /// Its slots are read as its descriptor says they are.
    Descriptor,
    /// It becomes an erased value, which a later read asks.
    Erased,
    /// A function takes it that needs no slots of it.
    Handed,
    /// Something reads or writes a slot, or hands the array on.
    Slots,
}

/// Each value a function reads, and the operation that does; `None` for one a
/// block passes on or returns.
fn each_use(func: &Func, mut found: impl FnMut(ValueId, Option<&OpKind>)) {
    for block in &func.blocks {
        for &id in &block.ops {
            let kind = &func.value(id).kind;
            for value in verify::reads(kind).to_vec() {
                found(value, Some(kind));
            }
        }
        for value in verify::terminator_operands(&block.terminator) {
            found(value, None);
        }
    }
}

/// The most that the uses of an array read out of an erased value ask of it.
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Asked {
    #[default]
    Nothing,
    /// Its identity is compared.
    Identity,
    /// A function that needs no slots of it takes it.
    Handed,
    /// Something reads or writes a slot, or hands the array on.
    Slots,
}

#[derive(Clone, Copy, Default)]
struct Uses {
    asked: Asked,
    /// It may be no array.
    unknown: bool,
}

/// Decide each [`OpKind::Unerase`] to an array: proved, or checked by the
/// backend ([`Licence::Slots`]). One whose slots nothing reads is no claim about
/// them, so its length is asked of the erased value instead.
pub(super) fn decide(program: &mut Program) {
    let asks = |program: &Program| {
        program.funcs.iter().any(|func| {
            super::widened_arrays::live(func).any(|(_, op)| {
                matches!(op.kind, OpKind::Unerase { .. })
                    && array_element(&op.ty)
                        .is_some_and(|element| program.claimed_arrays.cover(element))
            })
        })
    };
    if !asks(program) {
        return;
    }
    let jvm = program.backend == Some(Backend::Jvm);
    let mut flow = Flow::of(program);
    let Unchecked {
        unproved,
        rows,
        needs,
        arrivals,
    } = flow.unchecked(program);
    let Some(needs) = needs else {
        return;
    };
    for (func, unproved) in program.funcs.iter_mut().zip(unproved) {
        if !unproved.is_empty() {
            check(func, unproved, &needs, jvm);
        }
    }
    let families = flow.questioned_families(program, &arrivals);
    if !rows.is_empty() {
        for func in &mut program.funcs {
            check_rows(func, &rows, &needs, jvm);
        }
    }
    super::widened_arrays::unset::settle(program);
    super::widened_arrays::reference_families(program, &families);
}

#[derive(Default)]
pub(super) struct QuestionedFamilies {
    /// Typed names whose families can differ from a checked reader's.
    pub arrays: Vec<(usize, ValueId)>,
    pub checks: Vec<(usize, ValueId)>,
}

impl Flow {
    fn questioned_families(&mut self, program: &Program, arrivals: &[Set]) -> QuestionedFamilies {
        let mut questioned = QuestionedFamilies::default();
        let mut readers = vec![0; self.places()];
        for (index, func) in program.funcs.iter().enumerate() {
            for (id, op) in super::widened_arrays::live(func) {
                let OpKind::Unerase {
                    value,
                    licence: Licence::Slots,
                    ..
                } = op.kind
                else {
                    continue;
                };
                let Some(HirType::Managed(wanted)) = array_element(&op.ty) else {
                    continue;
                };
                let from = self.value(index, value);
                let (arriving, known) = self.kinds.of(arrivals[from]);
                let wanted = family(wanted);
                if !known
                    || arriving.iter().any(
                        |ty| matches!(ty, HirType::Managed(actual) if family(actual) != wanted),
                    )
                {
                    readers[from] |= 1 << wanted;
                    questioned.checks.push((index, id));
                }
            }
        }
        if questioned.checks.is_empty() {
            return questioned;
        }
        self.grow(&mut readers, true);
        for (index, func) in program.funcs.iter().enumerate() {
            for (id, op) in super::widened_arrays::live(func) {
                if let OpKind::Erase { value, .. } = op.kind
                    && let Some(HirType::Managed(element)) = array_element(&func.value(value).ty)
                    && readers[self.value(index, id)] & !(1 << family(element)) != 0
                {
                    questioned.arrays.push((index, value));
                }
            }
        }
        questioned
    }
}

/// The arrays function `index` reads out of an erased value that may be of
/// another kind than it names. What the rows of one may differ in joins `rows`.
fn unproved_in(
    program: &Program,
    flow: &Flow,
    arrivals: &[Set],
    index: usize,
    rows: &mut Vec<HirType>,
) -> FxHashMap<ValueId, Uses> {
    let mut unproved = FxHashMap::default();
    for (id, op) in super::widened_arrays::live(&program.funcs[index]) {
        let OpKind::Unerase { value, .. } = op.kind else {
            continue;
        };
        let Some(wanted) =
            array_element(&op.ty).filter(|wanted| program.claimed_arrays.cover(wanted))
        else {
            continue;
        };
        let set = arrivals[flow.value(index, value)];
        let (arriving, known) = flow.kinds.of(set);
        // An `unknown[]` out of an `unknown` may be nothing like an array.
        let all = known && (*wanted != HirType::Erased || set & NO_ARRAY == 0);
        let wants = storage(wanted);
        let rows_differ =
            array_element(wanted).is_some() && arriving.iter().any(|&kind| *kind != wants);
        let mut row = rows_differ.then_some(wanted);
        while let Some(array) = row.filter(|row| array_element(row).is_some()) {
            if !rows.contains(array) {
                rows.push(array.clone());
            }
            row = array_element(array);
        }
        if !all || arriving.iter().any(|kind| !same_slots(kind, &wants)) {
            let unknown = !known || set & NO_ARRAY != 0;
            unproved.insert(
                id,
                Uses {
                    unknown,
                    ..Uses::default()
                },
            );
        }
    }
    unproved
}

/// The row of a type in `rows` that `op` reads out of an array of them.
fn reads_a_row(func: &Func, op: &Op, rows: &[HirType]) -> bool {
    let from = match &op.kind {
        OpKind::ArrayGet { array, .. } => Some(*array),
        OpKind::Call {
            callee: Callee::External(name),
            args,
            ..
        } if super::array_helpers::operation(name).is_some() => args.first().copied(),
        _ => None,
    };
    from.and_then(|array| array_element(&func.value(array).ty))
        .is_some_and(|row| *row == op.ty && rows.contains(row))
}

/// What [`Flow::unchecked`] finds.
pub(super) struct Unchecked {
    /// The kinds of array that can be at each place.
    pub(super) arrivals: Vec<Set>,
    /// Of each function, the reads that are not proved.
    unproved: Vec<FxHashMap<ValueId, Uses>>,
    /// The types of the rows that may be of another kind.
    rows: Vec<HirType>,
    /// `None` where every read is proved.
    needs: Option<Needs>,
}

impl Flow {
    /// [`Self::arrivals`], and what is read out of an erased value as an array
    /// of a kind it may not be. An array no check stops goes on under a name
    /// that is not its kind's, so each is followed, until there is no more.
    pub(super) fn unchecked(&mut self, program: &Program) -> Unchecked {
        let mut needs = None;
        loop {
            let arrivals = self.arrivals(program);
            let mut rows = Vec::new();
            let mut unproved = Vec::with_capacity(program.funcs.len());
            for index in 0..program.funcs.len() {
                unproved.push(unproved_in(program, self, &arrivals, index, &mut rows));
            }
            let proved = rows.is_empty() && unproved.iter().all(FxHashMap::is_empty);
            if proved
                || !self.follow_unchecked(
                    program,
                    needs.get_or_insert_with(|| Needs::of(program)),
                    &unproved,
                    &rows,
                )
            {
                return Unchecked {
                    arrivals,
                    unproved,
                    rows,
                    needs,
                };
            }
        }
    }

    /// Follow the arrays that keep whatever slots they have, since nothing
    /// reads one through their name: a row, and an argument. Where such a name
    /// is erased again, what is there is not what the name says. Whether that is
    /// news.
    fn follow_unchecked(
        &mut self,
        program: &Program,
        needs: &Needs,
        unproved: &[FxHashMap<ValueId, Uses>],
        rows: &[HirType],
    ) -> bool {
        let mut edges: FxHashSet<(u32, u32)> = self.edges.iter().copied().collect();
        let before = edges.len();
        let end = |place: usize| u32::try_from(place).expect("a program's places fit a u32");
        // Each name, and the place what it names came from.
        let mut names: Vec<(usize, ValueId, usize)> = Vec::new();
        for (index, func) in program.funcs.iter().enumerate() {
            for &id in unproved[index].keys() {
                if let OpKind::Unerase { value, .. } = func.value(id).kind {
                    names.push((index, id, self.value(index, value)));
                }
            }
            if !rows.is_empty() {
                let read = super::widened_arrays::live(func)
                    .filter(|(_, op)| reads_a_row(func, op, rows))
                    .map(|(id, _)| (index, id, self.pool));
                names.extend(read);
            }
        }
        let mut handed: FxHashSet<usize> = FxHashSet::default();
        // The operations that read each array, found once for each function.
        let mut readers: FxHashMap<usize, FxHashMap<ValueId, Vec<ValueId>>> = FxHashMap::default();
        while let Some((index, array, from)) = names.pop() {
            let func = &program.funcs[index];
            let readers = readers.entry(index).or_insert_with(|| {
                let mut readers: FxHashMap<ValueId, Vec<ValueId>> = FxHashMap::default();
                for (id, op) in super::widened_arrays::live(func) {
                    for value in verify::reads(&op.kind).to_vec() {
                        if array_element(&func.value(value).ty).is_some() {
                            readers.entry(value).or_default().push(id);
                        }
                    }
                }
                readers
            });
            for &id in readers.get(&array).into_iter().flatten() {
                let op = func.value(id);
                match (needs.takes(&op.kind, array), &op.kind) {
                    (Takes::Erased, _) => {
                        edges.insert((end(from), end(self.value(index, id))));
                    }
                    (Takes::Handed, OpKind::Call { callee, args, .. }) => {
                        for &callee in needs.targets(callee) {
                            for (at, _) in args.iter().enumerate().filter(|(_, arg)| **arg == array)
                            {
                                let place = self.param(callee, at);
                                edges.insert((end(from), end(place)));
                                if handed.insert(place) {
                                    names.extend(
                                        parameter_values(&program.funcs[callee], at)
                                            .map(|id| (callee, id, place)),
                                    );
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        if edges.len() == before {
            return false;
        }
        self.edges = edges.into_iter().collect();
        true
    }
}

fn parameter_values(func: &Func, at: usize) -> impl Iterator<Item = ValueId> + '_ {
    func.values
        .iter()
        .enumerate()
        .filter(move |(_, op)| matches!(op.kind, OpKind::Param(param) if param as usize == at))
        .map(|(id, _)| ValueId(u32::try_from(id).expect("a function's values fit a u32")))
}

fn check(func: &mut Func, mut unproved: FxHashMap<ValueId, Uses>, needs: &Needs, jvm: bool) {
    let mut lengths = Vec::new();
    for block in &func.blocks {
        for &id in &block.ops {
            let kind = &func.value(id).kind;
            for value in verify::reads(kind).to_vec() {
                let Some(uses) = unproved.get_mut(&value) else {
                    continue;
                };
                let asked = match needs.takes(kind, value) {
                    Takes::Length => {
                        lengths.push((id, value));
                        continue;
                    }
                    Takes::Nothing => Asked::Nothing,
                    Takes::Identity => Asked::Identity,
                    Takes::Handed => Asked::Handed,
                    Takes::Descriptor | Takes::Erased | Takes::Slots => Asked::Slots,
                };
                uses.asked = uses.asked.max(asked);
            }
        }
        for value in verify::terminator_operands(&block.terminator) {
            if let Some(uses) = unproved.get_mut(&value) {
                uses.asked = Asked::Slots;
            }
        }
    }
    let licence = |uses: Uses| match uses.asked {
        Asked::Slots => Some(Licence::Slots),
        Asked::Handed if uses.unknown => Some(Licence::Slots),
        Asked::Handed | Asked::Identity => jvm.then_some(Licence::Class),
        Asked::Nothing => None,
    };
    for (id, array) in lengths {
        let uses = unproved[&array];
        if licence(uses).is_none()
            && uses.asked < Asked::Handed
            && let OpKind::Unerase { value, .. } = func.value(array).kind
        {
            func.values[id.0 as usize].kind = OpKind::Length(value);
        }
    }
    for (&id, &uses) in &unproved {
        if let Some(asked) = licence(uses)
            && let OpKind::Unerase { licence, .. } = &mut func.values[id.0 as usize].kind
        {
            *licence = asked;
        }
    }
    let unread = |id: &ValueId| {
        unproved
            .get(id)
            .is_some_and(|uses| uses.asked == Asked::Nothing)
    };
    for block in &mut func.blocks {
        block.ops.retain(|id| !unread(id));
    }
}

/// Check each row an array of `rows` gives, where something reads its slots.
/// Every array of references has one descriptor, which does not say what its
/// rows hold, so the row does: it is read as the erased value it may be, and
/// that read is checked.
fn check_rows(func: &mut Func, rows: &[HirType], needs: &Needs, jvm: bool) {
    let mut asked: FxHashMap<ValueId, Licence> = super::widened_arrays::live(func)
        .filter(|(_, op)| reads_a_row(func, op, rows))
        .map(|(id, _)| (id, Licence::Class))
        .collect();
    if asked.is_empty() {
        return;
    }
    each_use(func, |value, used| {
        if let Some(licence) = asked.get_mut(&value)
            && used.is_none_or(|kind| needs.takes(kind, value) == Takes::Slots)
        {
            *licence = Licence::Slots;
        }
    });
    for block in 0..func.blocks.len() {
        let ops = std::mem::take(&mut func.blocks[block].ops);
        let mut placed = Vec::with_capacity(ops.len());
        for id in ops {
            let licence = match asked.get(&id) {
                Some(&licence) if jvm || licence == Licence::Slots => licence,
                _ => {
                    placed.push(id);
                    continue;
                }
            };
            // The read keeps its operation under a new name, and the name its
            // readers know becomes the checked row.
            let op = func.value(id).clone();
            let (ty, origin) = (op.ty.clone(), op.origin.clone());
            let read = push(func, op);
            let erased = push(
                func,
                Op {
                    kind: OpKind::Erase {
                        value: read,
                        absent: Absent::Undefined,
                        slots: Absent::Impossible,
                    },
                    ty: HirType::Erased,
                    origin: origin.clone(),
                },
            );
            func.values[id.0 as usize] = Op {
                kind: OpKind::Unerase {
                    value: erased,
                    failure: None,
                    licence,
                    slots: Absent::Impossible,
                },
                ty,
                origin,
            };
            placed.extend([read, erased, id]);
        }
        func.blocks[block].ops = placed;
    }
}

fn push(func: &mut Func, op: Op) -> ValueId {
    let id = ValueId(u32::try_from(func.values.len()).expect("HIR value limit"));
    func.values.push(op);
    id
}
