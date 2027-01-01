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
//! one array; and an array's length and element storage, its extent, the same
//! way: an append or a resize anywhere may move the storage a loop holds
//! ([`super::array_storage`]). The helper contract distinguishes a change
//! in extent from one that just replaces or reorders elements.
//! `helpers_that_resize_arrays_store_their_extent` checks the contract
//! against writes to an array's storage or length in `runtime/c`.

pub(super) mod helpers;

use rustc_hash::FxHashMap;

use super::memory::outcomes::Exit;
use super::{Callee, FieldArm, Func, HirType, ManagedType, OpKind, Program, TypeId, ValueId};
use helpers::{Stores, array_stores, helper_stores};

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
    /// Stores an element at an index that may lie past the end, which appends
    /// and may move the array's element storage: an element and the array's
    /// extent ([`Key::Extent`]).
    GrowsElement,
    /// Reads inside the arguments and writes array elements, possibly
    /// changing the length or moving their backing storage.
    WritesArray { extent: bool },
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
        OpKind::ArrayGet { .. } | OpKind::RecordField { stored: None, .. } => Effect::LoadsElement,
        OpKind::RecordSlot { grow: true, .. } => Effect::GrowsElement,
        OpKind::GlobalSet { global, .. } => Effect::Global(*global),
        OpKind::FieldSet { object, field, .. } => Effect::Field(type_of(object), *field),
        OpKind::OpenFieldSet { arms, .. } => Effect::Arms(arms),
        OpKind::ArraySet { .. } if super::store_may_grow(func, kind) => Effect::GrowsElement,
        OpKind::ArraySet { .. }
        | OpKind::RecordField {
            stored: Some(_), ..
        } => Effect::Element,
        OpKind::Call { callee, args, .. } => match callee {
            Callee::Direct(name) => Effect::Calls(name),
            Callee::Virtual { slot, .. } => Effect::Dispatches(*slot),
            Callee::External(_) if around.exit.terminates(kind) => Effect::Nothing,
            Callee::External(name) => external_effect(func, name, args, around.foreign_counts),
            Callee::Native(_) | Callee::Closure { .. } => Effect::Runs,
        },
        OpKind::Await { .. } | OpKind::Yield { .. } | OpKind::Suspend { .. } => Effect::Suspends,
        OpKind::NativeStore { .. }
        | OpKind::NativeBitStore { .. }
        | OpKind::NativeCopy { .. }
        | OpKind::NativeFree { .. }
        | OpKind::Release { .. }
        | OpKind::Validation { .. } => Effect::Runs,
        // Every other operation loads and stores no slot and runs no code.
        // Listed, so a new operation has to be placed here before it compiles.
        // A subscription is one: it queues what runs once this function has
        // left, whether the promise has settled or not
        // (`nts_promise_subscribe`), and gives nothing up.
        OpKind::RecordSlot { .. }
        | OpKind::PromiseSubscribe { .. }
        | OpKind::StringFragment { .. }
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
        | OpKind::OwnFrame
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
        | OpKind::ViewOfClass { .. }
        | OpKind::IndexPresent { .. }
        | OpKind::KeyIndex { .. } => Effect::Nothing,
    }
}

fn external_effect(
    func: &Func,
    name: &str,
    args: &[ValueId],
    foreign_counts: bool,
) -> Effect<'static> {
    let handed = |inside: fn(&HirType) -> bool| args.iter().any(|&arg| inside(&func.value(arg).ty));
    match helper_stores(name, foreign_counts) {
        Stores::Nothing => {
            if handed(can_look_into) {
                Effect::LoadsThrough
            } else {
                Effect::Nothing
            }
        }
        Stores::Elements => Effect::WritesArray { extent: false },
        Stores::Extent => Effect::WritesArray { extent: true },
        Stores::Every if super::runtime::makes_a_view_or_buffer(name) => Effect::LoadsThrough,
        Stores::Every
            if handed(|ty| {
                matches!(
                    ty,
                    HirType::Erased | HirType::Managed(ManagedType::Object(_))
                )
            }) =>
        {
            Effect::Through
        }
        Stores::Every => Effect::Runs,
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
    /// The length and the element storage of any array: what a store that
    /// may append, or a helper that resizes, moves. A loop that indexes an
    /// array through one load of its storage ([`super::array_storage`]) holds
    /// only while nothing in it may store this.
    Extent,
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
    arrays: ArrayParts,
}

/// What of arrays something may touch: an element of any, and the extent of
/// any ([`Key::Extent`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct ArrayParts {
    elements: bool,
    extents: bool,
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
                Key::Element => self.arrays.elements,
                Key::Extent => self.arrays.extents,
            }
    }

    fn add(&mut self, key: Key) {
        match key {
            Key::Global(global) => insert_sorted(&mut self.globals, global),
            Key::Field(Some(storage)) => insert_sorted(&mut self.fields, storage),
            Key::Field(None) => self.any_field = true,
            Key::Element => self.arrays.elements = true,
            Key::Extent => self.arrays.extents = true,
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
        self.arrays.elements |= other.arrays.elements;
        self.arrays.extents |= other.arrays.extents;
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
    /// It may take elements off an array it did not make.
    shortens: bool,
}

impl Summary {
    fn absorb(&mut self, other: &Self) {
        self.loads.absorb(&other.loads);
        self.stores.absorb(&other.stores);
        self.shortens |= other.shortens;
    }

    fn everything() -> Self {
        let all = Touches {
            everything: true,
            ..Touches::default()
        };
        Self {
            loads: all.clone(),
            stores: all,
            shortens: true,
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
    /// An element of any array and the extent of any array: a store that may
    /// append.
    Grows,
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
    /// Some operation of the program may make an array shorter.
    shortens: bool,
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
            shortens: program
                .funcs
                .iter()
                .flat_map(|func| &func.values)
                .any(|op| shortens_itself(&op.kind)),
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
            Effect::GrowsElement => (Reach::Nothing, Reach::Grows),
            Effect::WritesArray { extent } => (
                Reach::Inside,
                if extent {
                    Reach::Grows
                } else {
                    Reach::One(Key::Element)
                },
            ),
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

    /// Whether anything in the program may make an array shorter. Where
    /// nothing does, a length read once bounds its array for good.
    pub(super) const fn shortens_anywhere(&self) -> bool {
        self.shortens
    }

    /// Which array `op` may make shorter than it was: the one a helper takes
    /// elements off, or any, for a call that may reach such a helper.
    pub(super) fn shortened(&self, func: &Func, op: ValueId) -> Shortened {
        let kind = &func.value(op).kind;
        let called = |summary: Option<&Summary>| {
            if summary.is_none_or(|summary| summary.shortens) {
                Shortened::Any
            } else {
                Shortened::Nothing
            }
        };
        if !self.shortens {
            return Shortened::Nothing;
        }
        match effect(func, op, self.around) {
            Effect::Calls(name) => called(
                self.summaries
                    .as_ref()
                    .and_then(|all| all.functions.get(name)),
            ),
            Effect::Dispatches(slot) => {
                called(self.summaries.as_ref().and_then(|all| all.slots.get(&slot)))
            }
            Effect::Suspends => Shortened::Any,
            _ if runs_unseen_code(kind, self.around.foreign_counts) => Shortened::Any,
            _ if shortens_itself(kind) => {
                super::resized_array(func, kind).map_or(Shortened::Any, Shortened::Array)
            }
            _ => Shortened::Nothing,
        }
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
            (_, Key::Global(_) | Key::Element | Key::Extent) => false,
            (Some(one), Key::Field(Some(two))) => one == two,
            (_, Key::Field(_)) => true,
        };
        match reach {
            Reach::Nothing => false,
            Reach::One(one) => match (*one, key) {
                (Key::Global(a), Key::Global(b)) => a == b,
                (Key::Field(storage), Key::Field(_)) => field(storage),
                (Key::Element, Key::Element) | (Key::Extent, Key::Extent) => true,
                _ => false,
            },
            Reach::Arms(arms) => arms
                .iter()
                .any(|arm| field(self.storage.of_type(arm.ty, arm.field))),
            Reach::Shared(types, at) => {
                types.iter().any(|&ty| field(self.storage.of_type(ty, *at)))
            }
            Reach::Inside => matches!(key, Key::Field(_) | Key::Element),
            Reach::Grows => matches!(key, Key::Element | Key::Extent),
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
            shortens: true,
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

/// Which array an operation may leave with fewer elements than it had.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Shortened {
    Nothing,
    Array(ValueId),
    Any,
}

/// Whether an operation itself takes elements off an array it is handed. A
/// native function handed one may, as it may make one longer.
fn shortens_itself(kind: &OpKind) -> bool {
    match kind {
        OpKind::Call {
            callee: Callee::External(name),
            args,
            ..
        } => super::shortens_array(name, args),
        _ => super::call_may_grow(kind),
    }
}

/// Whether an operation runs code this cannot name, which may do anything the
/// program does. A suspension inside a callee runs nothing before the callee
/// returns, so only the caller asks about its own ([`SlotEffects::shortened`]).
fn runs_unseen_code(kind: &OpKind, foreign_counts: bool) -> bool {
    match kind {
        OpKind::Call {
            callee: Callee::External(name),
            ..
        } => array_stores(name, foreign_counts).map_or_else(
            || {
                !(super::runtime::cannot_write_authored_bindings(name)
                    || super::keeps_field_borrows(name, foreign_counts))
            },
            |stores| stores == Stores::Every,
        ),
        OpKind::Call {
            callee: Callee::Native(_) | Callee::Closure { .. },
            ..
        } => true,
        _ => false,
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
    let (own, edges): (Vec<Summary>, Vec<Vec<usize>>) = program
        .funcs
        .iter()
        .map(|func| summary_of_body(func, storage, around, &index, &implementations))
        .unzip();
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

/// What one body does by itself, and the functions it calls or may dispatch
/// to, each once.
fn summary_of_body(
    func: &Func,
    storage: &FieldStorage,
    around: Around,
    index: &FxHashMap<&str, usize>,
    implementations: &FxHashMap<u32, Vec<usize>>,
) -> (Summary, Vec<usize>) {
    let mut summary = Summary::default();
    let mut calls = Vec::new();
    let everything = |summary: &Summary, shortens: bool| Summary {
        shortens: summary.shortens || shortens,
        ..Summary::everything()
    };
    let fresh = |object: &ValueId| super::own::allocated_here(func, *object);
    for &op in func.blocks.iter().flat_map(|block| &block.ops) {
        let kind = &func.values[op.0 as usize].kind;
        summary.shortens |= runs_unseen_code(kind, around.foreign_counts)
            || shortens_itself(kind)
                && !matches!(kind, OpKind::Call { args, .. } if args.first().is_some_and(fresh));
        match (effect(func, op, around), kind) {
            (_, OpKind::FieldGet { object, .. } | OpKind::FieldSet { object, .. })
                if fresh(object) => {}
            (
                _,
                OpKind::ArrayGet { array, .. }
                | OpKind::ArraySet { array, .. }
                | OpKind::RecordSlot { array, .. }
                | OpKind::RecordField { array, .. },
            ) if fresh(array) => {}
            (Effect::Calls(name), _) => {
                if let Some(&callee) = index.get(name) {
                    calls.push(callee);
                } else {
                    summary = everything(&summary, true);
                }
            }
            (Effect::Dispatches(slot), _) => {
                calls.extend(implementations.get(&slot).into_iter().flatten().copied());
            }
            (Effect::Through | Effect::Runs, OpKind::Call { .. }) => {
                summary = everything(&summary, false);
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
    (summary, calls)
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
        Effect::GrowsElement => (Vec::new(), vec![Key::Element, Key::Extent]),
        Effect::WritesArray { extent } => {
            let mut stores = vec![Key::Element];
            if *extent {
                stores.push(Key::Extent);
            }
            (vec![Key::Field(None), Key::Element], stores)
        }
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

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use crate::c_source::{Owner, Token};
    use crate::hir::slot_effects::helpers::{Stores, helper_stores};

    /// Writes to an array's storage or length that change no array a program
    /// holds: the definition that makes them, why, and, where the reason
    /// rests on who calls it, the only callers it may have.
    const NOT_RESIZING: &[(&str, &str, Option<&[&str]>)] = &[
        (
            "nts_array_shape",
            "sets up an array its caller has just allocated, which nothing named before",
            Some(&["nts_array_allocate", "nts_array_allocate_in"]),
        ),
        (
            "nts_free_storage",
            "clears the storage of an array being freed, which no live value names",
            None,
        ),
        (
            "nts_array_give_kind",
            "counts the slots of another width that fit the block of an empty array, which keeps \
             its block and its length",
            Some(&["nts_array_with_slots"]),
        ),
    ];

    /// Whether the tokens from `at` on assign the field just before them:
    /// `=`, a compound assignment, `++` or `--`; not `==`, `<=` or `>=`.
    fn assigns(tokens: &[Token<'_>], at: usize) -> bool {
        let text = |offset: usize| tokens.get(at + offset).map(|token| token.text);
        match (text(0), text(1)) {
            (Some("="), next) => next != Some("="),
            (Some("+"), Some("+"))
            | (Some("-"), Some("-"))
            | (Some("+" | "-" | "*" | "/" | "%" | "&" | "|" | "^"), Some("=")) => true,
            (Some("<"), Some("<")) | (Some(">"), Some(">")) => text(2) == Some("="),
            _ => false,
        }
    }

    /// Whether `++` or `--` ends just before `at`.
    fn steps_before(tokens: &[Token<'_>], at: usize) -> bool {
        at >= 2
            && matches!(
                (tokens[at - 2].text, tokens[at - 1].text),
                ("+", "+") | ("-", "-")
            )
    }

    /// Every definition in `runtime/c` that writes an array's element
    /// storage (`elements`, through any base: only `NtsArray` has one), its
    /// capacity or its `header.length` through a name declared `NtsArray *`
    /// in its parameters or body; and every definition's calls.
    fn scan() -> (BTreeSet<String>, BTreeMap<String, BTreeSet<String>>) {
        let runtime = crate::repo_input::directory("runtime/c");
        let mut writers = BTreeSet::new();
        let mut calls: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for entry in std::fs::read_dir(runtime.as_path()).expect("the runtime's sources") {
            let path = entry.expect("a runtime directory entry").path();
            if !path
                .extension()
                .is_some_and(|kind| kind == "c" || kind == "h")
            {
                continue;
            }
            let source = std::fs::read_to_string(&path).expect("a runtime source");
            scan_source(&source, &mut writers, &mut calls);
        }
        (writers, calls)
    }

    /// [`scan`] over one C source.
    fn scan_source(
        source: &str,
        writers: &mut BTreeSet<String>,
        calls: &mut BTreeMap<String, BTreeSet<String>>,
    ) {
        // Names declared `NtsArray *` since the last definition ended,
        // which a signature declares before its body opens.
        let mut pending: BTreeSet<String> = BTreeSet::new();
        let mut arrays: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut last = String::new();
        crate::c_source::walk(source, |tokens, at, owner| {
            let token = tokens[at].text;
            let declares = at >= 2
                && tokens[at - 1].text == "*"
                && tokens[at - 2].text == "NtsArray"
                && token.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            let name = match owner {
                Owner::Function(name) | Owner::Macro(name) => name,
                Owner::File | Owner::Directive => {
                    if !last.is_empty() || token == ";" {
                        pending.clear();
                        last.clear();
                    }
                    if declares {
                        pending.insert(token.to_owned());
                    }
                    return;
                }
            };
            if last != name {
                last = name.to_owned();
                arrays
                    .entry(name.to_owned())
                    .or_default()
                    .extend(std::mem::take(&mut pending));
            }
            let held = arrays.entry(name.to_owned()).or_default();
            if declares {
                held.insert(token.to_owned());
            }
            let text = |back: usize| at.checked_sub(back).map(|index| tokens[index].text);
            let resized = match token {
                "elements" => matches!(text(1), Some("->" | ".")) && assigns(tokens, at + 1),
                "capacity" => {
                    text(1) == Some("->")
                        && text(2).is_some_and(|base| held.contains(base))
                        && assigns(tokens, at + 1)
                }
                "length" => {
                    text(1) == Some(".")
                        && text(2) == Some("header")
                        && text(3) == Some("->")
                        && text(4).is_some_and(|base| held.contains(base))
                        && (assigns(tokens, at + 1) || steps_before(tokens, at - 4))
                }
                _ => false,
            };
            if resized {
                writers.insert(name.to_owned());
            }
            if tokens.get(at + 1).is_some_and(|next| next.text == "(")
                && token.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            {
                calls
                    .entry(name.to_owned())
                    .or_default()
                    .insert(token.to_owned());
            }
        });
    }

    /// Each exemption that rests on who calls it, with the callers the scan
    /// found when they are not exactly the ones named beside it.
    fn exempt_callers_differ(calls: &BTreeMap<String, BTreeSet<String>>) -> Vec<String> {
        NOT_RESIZING
            .iter()
            .filter_map(|(exempt, _, only)| {
                let only = (*only)?;
                let found: Vec<&str> = calls
                    .iter()
                    .filter(|(_, callees)| callees.contains(*exempt))
                    .map(|(caller, _)| caller.as_str())
                    .collect();
                (found != only)
                    .then(|| format!("{exempt} is called by {found:?}, not only {only:?}"))
            })
            .collect()
    }

    /// Guard: a view of an array's element storage held across a loop
    /// ([`super::super::array_storage`]) is right only while nothing in the
    /// loop stores [`super::Key::Extent`]. Every helper that writes an array's
    /// storage or length, or calls one that does, must carry that effect. The scan reads `runtime/c` itself, so a
    /// helper that starts resizing arrays the day it lands fails here by name,
    /// where a hand-kept list of resizing helpers would miss it.
    #[test]
    fn helpers_that_resize_arrays_store_their_extent() {
        let (mut writers, calls) = scan();
        for name in ["nts_array_grow_to", "nts_append_slot", "nts_array_pop"] {
            assert!(writers.contains(name), "the scan finds {name}: {writers:?}");
        }
        for (exempt, _, _) in NOT_RESIZING {
            assert!(
                writers.remove(*exempt),
                "{exempt} writes an array's storage"
            );
        }
        let mut callers: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (caller, callees) in &calls {
            for callee in callees {
                callers.entry(callee).or_default().push(caller);
            }
        }
        let differ = exempt_callers_differ(&calls);
        assert!(
            differ.is_empty(),
            "an exemption holds only for the callers named beside it: {differ:?}"
        );
        let mut reaching: BTreeSet<&str> = BTreeSet::new();
        let mut work: Vec<&str> = writers.iter().map(String::as_str).collect();
        while let Some(name) = work.pop() {
            if NOT_RESIZING.iter().any(|(exempt, _, _)| *exempt == name) || !reaching.insert(name) {
                continue;
            }
            work.extend(callers.get(name).into_iter().flatten().copied());
        }
        assert!(
            reaching.contains("nts_array_push_ref"),
            "the call closure reaches a helper the program calls"
        );
        let missing_extent: Vec<&str> = super::super::runtime::helper_names()
            .filter(|name| reaching.contains(name))
            .filter(|name| {
                matches!(
                    helper_stores(name, false),
                    Stores::Nothing | Stores::Elements
                ) || super::super::runtime::makes_a_view_or_buffer(name)
            })
            .collect();
        assert!(
            missing_extent.is_empty(),
            "these helpers resize an array without an extent effect: {missing_extent:?}"
        );
    }

    /// Guard: a take's slot may stay uncounted across a helper only while that
    /// helper cannot start a cycle collection
    /// ([`super::super::runtime::polls_no_collector`]). The call closure of
    /// `runtime/c` answers which can, so a listed helper that starts giving
    /// references back fails here by name.
    #[test]
    fn helpers_listed_as_polling_nothing_reach_no_collection() {
        // The one path into a poll that is not one: it hands the slow release
        // a string, which is no candidate and frees without a drain.
        const RELEASES_ONLY_A_STRING: &[&str] = &["nts_str_retire"];
        let (_, calls) = scan();
        let mut callers: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (caller, callees) in &calls {
            for callee in callees {
                callers.entry(callee).or_default().push(caller);
            }
        }
        let mut reaching: BTreeSet<&str> = BTreeSet::new();
        let mut work = vec!["nts_maybe_collect", "nts_collect_cycles", "nts_release"];
        while let Some(name) = work.pop() {
            if !RELEASES_ONLY_A_STRING.contains(&name) && reaching.insert(name) {
                work.extend(callers.get(name).into_iter().flatten().copied());
            }
        }
        assert!(
            reaching.contains("nts_array_pop_ref") || reaching.contains("nts_map_delete"),
            "the closure reaches a helper that gives a reference back"
        );
        let polling: Vec<&str> = super::super::runtime::helper_names()
            .filter(|name| reaching.contains(name))
            .filter(|name| super::super::runtime::polls_no_collector(name))
            .collect();
        assert!(
            polling.is_empty(),
            "these helpers are listed as starting no collection and can: {polling:?}"
        );
    }

    /// `nts_array_shape` writes the storage of whatever array it is handed,
    /// so it is exempt only while its callers hand it one they have just
    /// allocated: a third caller, which might hand it one a program holds,
    /// fails the guard by name.
    #[test]
    fn a_new_caller_of_an_exempt_writer_fails_by_name() {
        use std::fmt::Write as _;

        let source = |callers: &[&str]| {
            let mut text = String::from(
                "static void nts_array_shape(NtsArray *array, uint32_t count) {\n\
                 \x20 array->capacity = count;\n}\n\
                 NtsArray *nts_array_with_slots(NtsArray *array) {\n\
                 \x20 nts_array_give_kind(array);\n  return array;\n}\n",
            );
            for caller in callers {
                let _ = write!(
                    text,
                    "static NtsArray *{caller}(NtsArray *array) {{\n\
                     \x20 nts_array_shape(array, 0);\n  return array;\n}}\n"
                );
            }
            let (mut writers, mut calls) = (BTreeSet::new(), BTreeMap::new());
            scan_source(&text, &mut writers, &mut calls);
            assert!(writers.contains("nts_array_shape"));
            exempt_callers_differ(&calls)
        };
        let allocators = ["nts_array_allocate", "nts_array_allocate_in"];
        assert_eq!(source(&allocators), Vec::<String>::new());
        let differ = source(&[allocators[0], allocators[1], "nts_array_reshape"]);
        assert!(
            differ.len() == 1 && differ[0].contains("nts_array_reshape"),
            "{differ:?}"
        );
    }
}
