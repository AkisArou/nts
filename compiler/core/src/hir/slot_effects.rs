//! What an operation may load from, and store to, the program's slots.
//!
//! **One owner for one question.** A module binding, a field and an array
//! element are slots: a read of one can be answered by an earlier read only
//! while nothing between them may store it ([`super::cse::same_slot_reads`]),
//! and a load can take a slot's reference only while nothing reaches the slot
//! before the store that overwrites it ([`super::own`]'s `taking`). Both ask
//! what each operation between may do to the slot, and both ask it here.
//!
//! **Loads as well as stores.** A take leaves the slot naming a string the
//! slot no longer holds. While the taken value is still used, that string is
//! alive and a reader of the slot sees what JavaScript does; after its last
//! use released it, or an append consumed it, a reader of the slot finds freed
//! memory. So a take asks whether an operation may *load* the slot, which a
//! read made once never needs to.
//!
//! **A call is its callee's closure.** A function's summary is every slot its
//! body and every function it can reach loads and stores, computed once per
//! program over the call graph's strongly connected components, callees first
//! ([`Summaries`]). A dispatch reaches every implementation its slot has, as
//! [`super::own`]'s `mutating` reads one. Code nothing here can name -- a
//! closure call, a native function, a runtime helper that may run the
//! program's code -- may load and store every slot.
//!
//! **Slots are named by storage.** A module binding by its index; a field by
//! the storage its `(type, field)` names ([`FieldStorage`]), so a write through
//! a base class or an interface view reaches the same field read through a
//! subclass; an element by being one, since two values naming arrays may name
//! one array.

use rustc_hash::FxHashMap;

use super::memory::outcomes::Exit;
use super::{Callee, FieldArm, Func, HirType, ManagedType, OpKind, Program, TypeId, ValueId};

/// What the program around a function says about its calls: whether its
/// entry ends the process on an uncaught throw, and whether giving up a value
/// can run foreign code. The same two facts ownership asks.
#[derive(Clone, Copy)]
pub(super) struct Around {
    pub(super) exit: Exit,
    pub(super) foreign_counts: bool,
}

impl Around {
    pub(super) fn of(program: &Program) -> Self {
        Self {
            exit: Exit::of(program),
            foreign_counts: super::own::holds_foreign_counts(program),
        }
    }
}

/// What an operation may do to a slot.
pub(super) enum Effect<'f> {
    /// Loads and stores no slot.
    Nothing,
    /// Loads this module binding.
    LoadsGlobal(u32),
    /// Loads this field through an object of the type given.
    LoadsField(&'f HirType, u32),
    /// Loads the field each arm of an open read names.
    LoadsArms(&'f [FieldArm]),
    /// Loads one field through whichever of these types arrives.
    LoadsShared(&'f [TypeId], u32),
    /// Loads an element.
    LoadsElement,
    /// A runtime helper that stores nothing and runs none of the program's
    /// code, handed something it can look into: it may load any field or
    /// element of what it reaches, and no module binding.
    LoadsThrough,
    /// Stores this module binding.
    Global(u32),
    /// Stores this field through an object of the type given.
    Field(&'f HirType, u32),
    /// Stores the field each arm of an open store names.
    Arms(&'f [FieldArm]),
    /// Stores an element.
    Element,
    /// Calls a function of this program: what its closure does ([`Summaries`]).
    Calls(&'f str),
    /// Dispatches through this slot: what any implementation's closure does.
    Dispatches(u32),
    /// A runtime helper that may store, handed an object or an erased value:
    /// it could write a field through it, which no `FieldSet` in the program
    /// shows, or run the program's code (an implicit `toString`, a getter, a
    /// comparator).
    Through,
    /// Code nothing here can see runs: a closure call, whose callee is not one
    /// function; a native function; a helper that may store and is handed
    /// nothing to store through, which may still call back into the program (a
    /// job queue, a timer); a store through a native pointer; a release; a
    /// validation that stays effectful.
    Runs,
    /// Other code runs before the function goes on: an `await`, a `yield`, a
    /// suspension.
    Suspends,
}

pub(super) fn effect(func: &Func, op: ValueId, around: Around) -> Effect<'_> {
    let kind = &func.values[op.0 as usize].kind;
    let type_of = |value: &ValueId| &func.values[value.0 as usize].ty;
    match kind {
        OpKind::GlobalGet(global) => Effect::LoadsGlobal(*global),
        OpKind::FieldGet { object, field } => Effect::LoadsField(type_of(object), *field),
        OpKind::OpenFieldGet { arms, .. } => Effect::LoadsArms(arms),
        OpKind::SharedFieldGet { arms, field, .. } => Effect::LoadsShared(arms, *field),
        OpKind::ArrayGet { .. } => Effect::LoadsElement,
        OpKind::GlobalSet { global, .. } => Effect::Global(*global),
        OpKind::FieldSet { object, field, .. } => Effect::Field(type_of(object), *field),
        OpKind::OpenFieldSet { arms, .. } => Effect::Arms(arms),
        OpKind::ArraySet { .. } => Effect::Element,
        OpKind::Call { callee, args, .. } => match callee {
            Callee::Direct(name) => Effect::Calls(name),
            Callee::Virtual { slot, .. } => Effect::Dispatches(*slot),
            Callee::External(name) => {
                let handed =
                    |inside: fn(&HirType) -> bool| args.iter().any(|arg| inside(type_of(arg)));
                if around.exit.terminates(kind) {
                    Effect::Nothing
                } else if super::runtime::leaves_slots_untouched(name, around.foreign_counts) {
                    if handed(can_look_into) {
                        Effect::LoadsThrough
                    } else {
                        Effect::Nothing
                    }
                } else if handed(|ty| {
                    matches!(
                        ty,
                        HirType::Erased | HirType::Managed(ManagedType::Object(_))
                    )
                }) {
                    Effect::Through
                } else {
                    Effect::Runs
                }
            }
            Callee::Native(_) | Callee::Closure { .. } => Effect::Runs,
        },
        OpKind::Await { .. } | OpKind::Yield { .. } | OpKind::Suspend { .. } => Effect::Suspends,
        OpKind::NativeStore { .. }
        | OpKind::NativeBitStore { .. }
        | OpKind::NativeCopy { .. }
        | OpKind::NativeFree { .. }
        | OpKind::Release { .. }
        | OpKind::Validation { .. }
        | OpKind::PromiseSubscribe { .. } => Effect::Runs,
        // Every other operation loads and stores no slot and runs no code.
        // Listed, so a new operation has to be placed here before it compiles.
        OpKind::StringFragment { .. }
        | OpKind::ConcatParts { .. }
        | OpKind::Optional { .. }
        | OpKind::OptionalDefined { .. }
        | OpKind::OptionalPayload { .. }
        | OpKind::ConstHandle { .. }
        | OpKind::NativeLoad { .. }
        | OpKind::NativeLocal { .. }
        | OpKind::ObjcClass { .. }
        | OpKind::ObjcSelector { .. }
        | OpKind::NativeSizeOf { .. }
        | OpKind::NativeMalloc { .. }
        | OpKind::NativePointerBits { .. }
        | OpKind::NativeStringView { .. }
        | OpKind::NativeIndexAddress { .. }
        | OpKind::NativeFieldAddress { .. }
        | OpKind::NativeBitLoad { .. }
        | OpKind::NativeBridge { .. }
        | OpKind::NativeBlock { .. }
        | OpKind::DelegateInvoke { .. }
        | OpKind::Param { .. }
        | OpKind::BlockParam { .. }
        | OpKind::ConstInt { .. }
        | OpKind::ConstFloat { .. }
        | OpKind::DispatchSlot { .. }
        | OpKind::ConstBool { .. }
        | OpKind::ConstString { .. }
        | OpKind::RegExpMatcher { .. }
        | OpKind::Provided { .. }
        | OpKind::ConstTemplate { .. }
        | OpKind::Erase { .. }
        | OpKind::TagOf { .. }
        | OpKind::Unerase { .. }
        | OpKind::Binary { .. }
        | OpKind::Unary { .. }
        | OpKind::Convert { .. }
        | OpKind::FieldView { .. }
        | OpKind::Return { .. }
        | OpKind::ArrayNew { .. }
        | OpKind::Length { .. }
        | OpKind::Retain { .. }
        | OpKind::StringUnitAt { .. }
        | OpKind::ConstNull
        | OpKind::ConstUndefined
        | OpKind::RefusedString
        | OpKind::ObjectNew { .. }
        | OpKind::CellReady { .. }
        | OpKind::ClosureStatic
        | OpKind::InstanceOf { .. }
        | OpKind::ViewOfClass { .. } => Effect::Nothing,
    }
}

/// Whether a helper handed a value of this type can reach a program slot
/// through it: anything that may hold a reference but a string, whose units
/// are no slot.
fn can_look_into(ty: &HirType) -> bool {
    ty.may_hold_a_reference() && !matches!(ty, HirType::Managed(ManagedType::String))
}

/// A slot, by what names its storage.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Key {
    /// A module binding, by index.
    Global(u32),
    /// A field, by its storage's number ([`FieldStorage`]); `None` for a
    /// type the table does not lay out, which may be any field.
    Field(Option<u32>),
    /// An element of any array.
    Element,
}

/// The storage a field of an object type names, numbered: one number for
/// every `(type, field)` that names the same slot of an object
/// ([`super::memory::field_storage`]). A class's field and the same field
/// read through a subclass, an interface view or an anonymous object type
/// share a number, so a write through any of them may replace what a read
/// through another loads.
#[derive(Debug, Default)]
pub(super) struct FieldStorage {
    keys: FxHashMap<(TypeId, u32), u32>,
}

impl FieldStorage {
    fn of(program: &Program) -> Self {
        let mut named = std::collections::BTreeMap::new();
        let mut keys = FxHashMap::default();
        for layout in &program.layouts {
            for (index, field) in layout.fields.iter().enumerate() {
                let next = u32::try_from(named.len()).unwrap_or(u32::MAX);
                let key = *named
                    .entry(super::memory::field_storage(field))
                    .or_insert(next);
                for &ty in &layout.types {
                    keys.insert((ty, u32::try_from(index).unwrap_or(u32::MAX)), key);
                }
            }
        }
        Self { keys }
    }

    /// The storage `field` of a `ty` object names, if the table lays it out.
    fn of_type(&self, ty: TypeId, field: u32) -> Option<u32> {
        self.keys.get(&(ty, field)).copied()
    }

    fn key(&self, ty: &HirType, field: u32) -> Option<u32> {
        match ty {
            HirType::Managed(ManagedType::Object(id)) => self.of_type(*id, field),
            _ => None,
        }
    }
}

/// The slots something may touch: every slot, or these.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Touches {
    everything: bool,
    /// Module bindings, sorted.
    globals: Vec<u32>,
    /// Field storages, sorted.
    fields: Vec<u32>,
    /// Some field the storage table does not name, which may be any.
    any_field: bool,
    elements: bool,
}

impl Touches {
    fn reaches(&self, key: Key) -> bool {
        self.everything
            || match key {
                Key::Global(global) => self.globals.binary_search(&global).is_ok(),
                Key::Field(None) => self.any_field || !self.fields.is_empty(),
                Key::Field(Some(storage)) => {
                    self.any_field || self.fields.binary_search(&storage).is_ok()
                }
                Key::Element => self.elements,
            }
    }

    fn add(&mut self, key: Key) {
        match key {
            Key::Global(global) => insert_sorted(&mut self.globals, global),
            Key::Field(Some(storage)) => insert_sorted(&mut self.fields, storage),
            Key::Field(None) => self.any_field = true,
            Key::Element => self.elements = true,
        }
    }

    fn absorb(&mut self, other: &Self) {
        if self.everything {
            return;
        }
        if other.everything {
            *self = Self {
                everything: true,
                ..Self::default()
            };
            return;
        }
        merge_sorted(&mut self.globals, &other.globals);
        merge_sorted(&mut self.fields, &other.fields);
        self.any_field |= other.any_field;
        self.elements |= other.elements;
    }
}

fn insert_sorted(into: &mut Vec<u32>, value: u32) {
    if let Err(place) = into.binary_search(&value) {
        into.insert(place, value);
    }
}

fn merge_sorted(into: &mut Vec<u32>, from: &[u32]) {
    if from.is_empty() {
        return;
    }
    into.extend_from_slice(from);
    into.sort_unstable();
    into.dedup();
}

/// What a function's closure may load and store.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Summary {
    loads: Touches,
    stores: Touches,
}

impl Summary {
    fn absorb(&mut self, other: &Self) {
        self.loads.absorb(&other.loads);
        self.stores.absorb(&other.stores);
    }

    fn everything() -> Self {
        let all = Touches {
            everything: true,
            ..Touches::default()
        };
        Self {
            loads: all.clone(),
            stores: all,
        }
    }
}

/// Every function's and every dispatch slot's [`Summary`].
#[derive(Debug, Default)]
struct Summaries {
    functions: FxHashMap<String, Summary>,
    slots: FxHashMap<u32, Summary>,
}

/// The slots one operation may reach, before they are asked about one slot.
pub(super) enum Reach<'a> {
    Nothing,
    One(Key),
    Arms(&'a [FieldArm]),
    Shared(&'a [TypeId], u32),
    /// Any field and any element, and no module binding.
    Inside,
    Closure(&'a Touches),
    Everything,
}

/// What one operation may load and may store.
pub(super) struct Access<'a> {
    pub(super) loads: Reach<'a>,
    pub(super) stores: Reach<'a>,
}

/// What may load and store each slot, across the whole program.
pub(super) struct SlotEffects {
    around: Around,
    storage: FieldStorage,
    /// `None` where nobody asked, and then every call may touch every slot.
    summaries: Option<Summaries>,
}

impl SlotEffects {
    pub(super) fn of(program: &Program) -> Self {
        Self::with(program, Around::of(program))
    }

    pub(super) fn with(program: &Program, around: Around) -> Self {
        let storage = FieldStorage::of(program);
        let summaries = summarize(program, &storage, around);
        Self {
            around,
            storage,
            summaries: Some(summaries),
        }
    }

    /// The slot a load or store of `field` through `object` names.
    pub(super) fn field(&self, func: &Func, object: ValueId, field: u32) -> Key {
        Key::Field(self.storage.key(&func.values[object.0 as usize].ty, field))
    }

    /// What `op` may load and store.
    pub(super) fn access<'a>(&'a self, func: &'a Func, op: ValueId) -> Access<'a> {
        let (loads, stores) = match effect(func, op, self.around) {
            Effect::Nothing => (Reach::Nothing, Reach::Nothing),
            Effect::LoadsGlobal(global) => (Reach::One(Key::Global(global)), Reach::Nothing),
            Effect::LoadsField(ty, field) => (
                Reach::One(Key::Field(self.storage.key(ty, field))),
                Reach::Nothing,
            ),
            Effect::LoadsArms(arms) => (Reach::Arms(arms), Reach::Nothing),
            Effect::LoadsShared(types, field) => (Reach::Shared(types, field), Reach::Nothing),
            Effect::LoadsElement => (Reach::One(Key::Element), Reach::Nothing),
            Effect::LoadsThrough => (Reach::Inside, Reach::Nothing),
            Effect::Global(global) => (Reach::Nothing, Reach::One(Key::Global(global))),
            Effect::Field(ty, field) => (
                Reach::Nothing,
                Reach::One(Key::Field(self.storage.key(ty, field))),
            ),
            Effect::Arms(arms) => (Reach::Nothing, Reach::Arms(arms)),
            Effect::Element => (Reach::Nothing, Reach::One(Key::Element)),
            Effect::Calls(name) => {
                return Self::closure(
                    self.summaries
                        .as_ref()
                        .and_then(|all| all.functions.get(name)),
                );
            }
            Effect::Dispatches(slot) => {
                return Self::closure(self.summaries.as_ref().and_then(|all| all.slots.get(&slot)));
            }
            Effect::Through | Effect::Runs | Effect::Suspends => {
                (Reach::Everything, Reach::Everything)
            }
        };
        Access { loads, stores }
    }

    fn closure(summary: Option<&Summary>) -> Access<'_> {
        summary.map_or(
            Access {
                loads: Reach::Everything,
                stores: Reach::Everything,
            },
            |summary| Access {
                loads: Reach::Closure(&summary.loads),
                stores: Reach::Closure(&summary.stores),
            },
        )
    }

    /// Whether what an operation reaches includes `key`.
    pub(super) fn reaches(&self, reach: &Reach<'_>, key: Key) -> bool {
        let field = |storage: Option<u32>| match (storage, key) {
            (_, Key::Global(_) | Key::Element) => false,
            (Some(one), Key::Field(Some(two))) => one == two,
            (_, Key::Field(_)) => true,
        };
        match reach {
            Reach::Nothing => false,
            Reach::One(one) => match (*one, key) {
                (Key::Global(a), Key::Global(b)) => a == b,
                (Key::Field(storage), Key::Field(_)) => field(storage),
                (Key::Element, Key::Element) => true,
                _ => false,
            },
            Reach::Arms(arms) => arms
                .iter()
                .any(|arm| field(self.storage.of_type(arm.ty, arm.field))),
            Reach::Shared(types, at) => {
                types.iter().any(|&ty| field(self.storage.of_type(ty, *at)))
            }
            Reach::Inside => matches!(key, Key::Field(_) | Key::Element),
            Reach::Closure(touches) => touches.reaches(key),
            Reach::Everything => true,
        }
    }
}

/// Without a program, every call may touch every slot and an uncaught throw
/// may resume.
impl Default for SlotEffects {
    fn default() -> Self {
        Self {
            around: Around {
                exit: Exit::Unknown,
                foreign_counts: true,
            },
            storage: FieldStorage::default(),
            summaries: None,
        }
    }
}

impl std::fmt::Debug for SlotEffects {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SlotEffects")
            .field(
                "functions",
                &self.summaries.as_ref().map(|all| all.functions.len()),
            )
            .finish_non_exhaustive()
    }
}

/// Each function's closure, callees first.
///
/// What a function's own operations touch, where a store into an object or
/// array the function itself allocated touches nothing a caller holds (the
/// object did not exist when the caller loaded the slot), as `mutating`
/// reads one. A call into the program is an edge to its callee, and a
/// dispatch an edge to every implementation its slot has; the components of
/// the graph each take the union of their members and of every component
/// they reach, which Tarjan's order has finished first.
///
/// What runs inside a callee after it suspends runs after the caller's own
/// synchronous code, so a suspension inside the closure touches nothing a
/// caller's window between a load and a store can see; the caller's own
/// suspensions end everything ([`Effect::Suspends`]).
fn summarize(program: &Program, storage: &FieldStorage, around: Around) -> Summaries {
    let index: FxHashMap<&str, usize> = program
        .funcs
        .iter()
        .enumerate()
        .map(|(at, func)| (func.name.as_str(), at))
        .collect();
    let mut implementations: FxHashMap<u32, Vec<usize>> = FxHashMap::default();
    for layout in &program.layouts {
        for (&slot, method) in &layout.methods {
            if let Some(&at) = index.get(method.as_str()) {
                implementations.entry(slot).or_default().push(at);
            }
        }
    }
    let mut own: Vec<Summary> = Vec::with_capacity(program.funcs.len());
    let mut edges: Vec<Vec<usize>> = Vec::with_capacity(program.funcs.len());
    for func in &program.funcs {
        let mut summary = Summary::default();
        let mut calls = Vec::new();
        let fresh = |object: &ValueId| super::own::allocated_here(func, *object);
        for &op in func.blocks.iter().flat_map(|block| &block.ops) {
            let kind = &func.values[op.0 as usize].kind;
            match (effect(func, op, around), kind) {
                (_, OpKind::FieldGet { object, .. } | OpKind::FieldSet { object, .. })
                    if fresh(object) => {}
                (_, OpKind::ArrayGet { array, .. } | OpKind::ArraySet { array, .. })
                    if fresh(array) => {}
                (Effect::Calls(name), _) => match index.get(name) {
                    Some(&callee) => calls.push(callee),
                    None => summary = Summary::everything(),
                },
                (Effect::Dispatches(slot), _) => {
                    calls.extend(implementations.get(&slot).into_iter().flatten().copied());
                }
                (Effect::Through | Effect::Runs, OpKind::Call { .. }) => {
                    summary = Summary::everything();
                }
                (Effect::LoadsThrough, _) => {
                    summary.loads.add(Key::Field(None));
                    summary.loads.add(Key::Element);
                }
                (effect, _) => {
                    let (loads, stores) = touched(&effect, storage);
                    for key in loads {
                        summary.loads.add(key);
                    }
                    for key in stores {
                        summary.stores.add(key);
                    }
                }
            }
        }
        calls.sort_unstable();
        calls.dedup();
        own.push(summary);
        edges.push(calls);
    }
    let component = super::strongly_connected(&edges);
    let count = component.iter().copied().max().map_or(0, |last| last + 1);
    let mut members: Vec<Vec<usize>> = vec![Vec::new(); count];
    for (func, &at) in component.iter().enumerate() {
        members[at].push(func);
    }
    // Tarjan numbers a component after every component it reaches.
    let mut closed: Vec<Summary> = Vec::with_capacity(count);
    for group in &members {
        let mut summary = Summary::default();
        for &func in group {
            summary.absorb(&own[func]);
        }
        let this = closed.len();
        for &func in group {
            for &callee in &edges[func] {
                let reached = component[callee];
                if reached != this {
                    summary.absorb(&closed[reached]);
                }
            }
        }
        closed.push(summary);
    }
    let functions: FxHashMap<String, Summary> = program
        .funcs
        .iter()
        .enumerate()
        .map(|(at, func)| (func.name.clone(), closed[component[at]].clone()))
        .collect();
    let slots = implementations
        .into_iter()
        .map(|(slot, bodies)| {
            let mut summary = Summary::default();
            for body in bodies {
                summary.absorb(&closed[component[body]]);
            }
            (slot, summary)
        })
        .collect();
    Summaries { functions, slots }
}

/// The keys an operation's own load or store names, for a summary: the
/// effects that are neither a call nor code that runs.
fn touched(effect: &Effect<'_>, storage: &FieldStorage) -> (Vec<Key>, Vec<Key>) {
    let arms = |arms: &[FieldArm]| {
        arms.iter()
            .map(|arm| Key::Field(storage.of_type(arm.ty, arm.field)))
            .collect::<Vec<_>>()
    };
    match effect {
        Effect::LoadsGlobal(global) => (vec![Key::Global(*global)], Vec::new()),
        Effect::LoadsField(ty, field) => (vec![Key::Field(storage.key(ty, *field))], Vec::new()),
        Effect::LoadsArms(fields) => (arms(fields), Vec::new()),
        Effect::LoadsShared(types, field) => (
            types
                .iter()
                .map(|&ty| Key::Field(storage.of_type(ty, *field)))
                .collect(),
            Vec::new(),
        ),
        Effect::LoadsElement => (vec![Key::Element], Vec::new()),
        Effect::Global(global) => (Vec::new(), vec![Key::Global(*global)]),
        Effect::Field(ty, field) => (Vec::new(), vec![Key::Field(storage.key(ty, *field))]),
        Effect::Arms(fields) => (Vec::new(), arms(fields)),
        Effect::Element => (Vec::new(), vec![Key::Element]),
        // A suspension, a release, a native store or a validation inside a
        // callee stores no slot of the program's: `mutating` reads a callee
        // the same way. A call is an edge, and code that runs is everything.
        Effect::Nothing
        | Effect::LoadsThrough
        | Effect::Calls(_)
        | Effect::Dispatches(_)
        | Effect::Through
        | Effect::Runs
        | Effect::Suspends => (Vec::new(), Vec::new()),
    }
}
