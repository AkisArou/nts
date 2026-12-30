//! Which fixed-layout owning edges a nonzero release may inspect.
//!
//! The generated probe decides whether a particular cycle is closed from
//! live counts and reciprocal fields. This plan only licenses the reads:
//! the slots are ordinary owning slots, including while RC moves references.

use std::collections::{BTreeMap, BTreeSet};

use super::{Callee, EntryUnwind, Func, HirType, Layout, OpKind, Program, ValueId, fields, own};

type Slot = (super::PropertyKey, Option<super::TypeId>);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Test {
    SelfEdge(usize),
    Pair {
        field: usize,
        peer: usize,
        back: usize,
    },
}

/// Empty until the RC pass has checked every live body.
#[derive(Clone, Debug, Default)]
pub struct Plan(BTreeMap<usize, Vec<Test>>);

impl Plan {
    #[must_use]
    pub fn for_layout(&self, layout: usize) -> &[Test] {
        self.0.get(&layout).map_or(&[], Vec::as_slice)
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

type Writers = BTreeMap<(usize, usize), BTreeSet<usize>>;

/// The writer evidence limits where a probe is worth emitting. It does not
/// license any instance or claim that two stores ever run together.
pub(super) struct Inputs {
    layouts: fields::LayoutIndex,
    writes: Writers,
    taken: BTreeSet<Slot>,
    /// Layouts the program allocates. No instance of another can be a member.
    made: BTreeSet<usize>,
    /// Suspended bodies: the runtime and a resumption name a frame, and write
    /// its fields, outside the program's own stores.
    frames: BTreeSet<usize>,
}

impl Inputs {
    pub(super) fn of(program: &Program) -> Option<Self> {
        if program.entry_unwind != Some(EntryUnwind::Terminal)
            || !program.foreign.is_empty()
            || own::holds_foreign_counts(program)
        {
            return None;
        }
        let layouts = fields::LayoutIndex::build(program);
        let mut writes = Writers::new();
        let mut made = BTreeSet::new();
        let mut frames: BTreeSet<_> = program
            .generators
            .iter()
            .filter_map(|generator| layouts.of_class(generator.frame.ty))
            .collect();
        let exit = super::memory::outcomes::Exit::of(program);
        for func in program.native_funcs() {
            for &id in func.blocks.iter().flat_map(|block| &block.ops) {
                match effect(func, id, exit) {
                    Effect::Nothing => {}
                    Effect::Unknown => return None,
                    Effect::Allocates => made.extend(layouts.of(&func.value(id).ty)),
                    Effect::Suspends(frame) => {
                        frames.insert(layouts.of(&func.value(frame).ty)?);
                    }
                    Effect::Stores {
                        object,
                        field,
                        value,
                    } => {
                        let source = func.value(value);
                        let holder = layouts.of(&func.value(object).ty)?;
                        let slot = program.layouts[holder].fields.get(field)?;
                        if !slot.ty.holds_a_pointer() || matches!(source.kind, OpKind::ConstNull) {
                            continue;
                        }
                        if !source.ty.is_counted() {
                            return None;
                        }
                        if let Some(target) = layouts.of(&source.ty) {
                            writes.entry((holder, field)).or_default().insert(target);
                        }
                    }
                }
            }
        }
        Some(Self {
            layouts,
            writes,
            taken: BTreeSet::new(),
            made,
            frames,
        })
    }

    /// A taken slot can physically name a pointer after transferring its
    /// count. Disqualify its whole layout, including outgoing slots the
    /// ordinary destruction callback would read, through every storage alias.
    pub(super) fn takes(&mut self, func: &Func, layouts: &[Layout], map: &own::Map) -> Option<()> {
        for &id in func.blocks.iter().flat_map(|block| &block.ops) {
            if map.of(id) != own::Ownership::Taken {
                continue;
            }
            match func.value(id).kind {
                OpKind::FieldGet { object, field } => {
                    let at = self.layouts.of(&func.value(object).ty)?;
                    self.taken
                        .insert(storage(layouts[at].fields.get(field as usize)?));
                }
                OpKind::ArrayGet { .. } | OpKind::GlobalGet(_) => {}
                _ => return None,
            }
        }
        Some(())
    }

    pub(super) fn finish(self, layouts: &[Layout]) -> Plan {
        let eligible: Vec<bool> = layouts
            .iter()
            .enumerate()
            .map(|(at, layout)| {
                self.made.contains(&at)
                    && !self.frames.contains(&at)
                    && layout
                        .fields
                        .iter()
                        .all(|field| !self.taken.contains(&storage(field)))
            })
            .collect();
        let mut plan = Plan::default();
        for (&(layout, field), peers) in &self.writes {
            if !eligible[layout] {
                continue;
            }
            let tests = plan.0.entry(layout).or_default();
            for &peer in peers {
                if !eligible[peer] {
                    continue;
                }
                if layout == peer {
                    add_test(tests, Test::SelfEdge(field));
                }
                for (&(_, back), owners) in self.writes.range((peer, 0)..=(peer, usize::MAX)) {
                    if owners.contains(&layout) {
                        add_test(tests, Test::Pair { field, peer, back });
                    }
                }
            }
        }
        plan.0.retain(|_, tests| !tests.is_empty());
        plan
    }
}

/// What one operation can do to the fields the plan reads.
enum Effect {
    Nothing,
    Stores {
        object: ValueId,
        field: usize,
        value: ValueId,
    },
    Allocates,
    Suspends(ValueId),
    /// A write that names no fixed field, or code the plan cannot see.
    Unknown,
}

/// Whether a runtime helper is handed an object and not known to leave its
/// fields alone. An unlisted helper may store.
fn runtime_call_may_store(func: &Func, name: &str, args: &[ValueId]) -> bool {
    args.iter()
        .any(|&value| may_reach_object(&func.value(value).ty))
        && !super::runtime::leaves_slots_untouched(name, false)
        && !super::runtime::cannot_write_authored_bindings(name)
        && !super::runtime::writes_only_its_table(name)
        && !super::keeps_field_borrows(name)
}

fn effect(func: &Func, id: ValueId, exit: super::memory::outcomes::Exit) -> Effect {
    let kind = &func.value(id).kind;
    match kind {
        OpKind::FieldSet {
            object,
            field,
            value,
        } => Effect::Stores {
            object: *object,
            field: *field as usize,
            value: *value,
        },
        OpKind::ObjectNew { .. } => Effect::Allocates,
        OpKind::Suspend { frame, .. } => Effect::Suspends(*frame),
        OpKind::Call {
            callee: Callee::External(name),
            args,
            ..
        } if !exit.terminates(kind) && runtime_call_may_store(func, name, args) =>
        {
            Effect::Unknown
        }
        OpKind::OpenFieldSet { .. }
        | OpKind::NativeStore { .. }
        | OpKind::NativeBitStore { .. }
        | OpKind::NativeCopy { .. }
        | OpKind::NativeBridge { .. }
        | OpKind::NativeBlock { .. }
        | OpKind::DelegateInvoke { .. }
        | OpKind::Call {
            callee: Callee::Native(_),
            ..
        }
        // Gone before RC, so nothing here describes them.
        | OpKind::Await { .. }
        | OpKind::Yield { .. }
        | OpKind::OwnFrame => Effect::Unknown,
        // None of these stores a reference into an object's field. Listed one
        // by one: a new operation has to be placed here before a program can
        // keep its plan.
        OpKind::StringFragment { .. }
        | OpKind::ConcatParts(_)
        | OpKind::Validation(_)
        | OpKind::Optional { .. }
        | OpKind::OptionalDefined(_)
        | OpKind::OptionalPayload(_)
        | OpKind::ConstHandle(_)
        | OpKind::NativeLoad { .. }
        | OpKind::NativeLocal { .. }
        | OpKind::ObjcClass { .. }
        | OpKind::ObjcSelector { .. }
        | OpKind::NativeSizeOf(_)
        | OpKind::NativeMalloc { .. }
        | OpKind::NativeFree { .. }
        | OpKind::NativePointerBits { .. }
        | OpKind::NativeStringView { .. }
        | OpKind::NativeIndexAddress { .. }
        | OpKind::NativeFieldAddress { .. }
        | OpKind::NativeBitLoad { .. }
        | OpKind::Param(_)
        | OpKind::BlockParam(_)
        | OpKind::ConstInt(_)
        | OpKind::ConstFloat(_)
        | OpKind::DispatchSlot(_)
        | OpKind::ConstBool(_)
        | OpKind::ConstString(_)
        | OpKind::RegExpMatcher(_)
        | OpKind::Provided(_)
        | OpKind::ConstTemplate { .. }
        | OpKind::Erase { .. }
        | OpKind::TagOf { .. }
        | OpKind::Unerase { .. }
        | OpKind::Binary { .. }
        | OpKind::Unary { .. }
        | OpKind::Convert(_)
        | OpKind::FieldView { .. }
        | OpKind::Call { .. }
        | OpKind::Return(_)
        | OpKind::ArrayNew { .. }
        | OpKind::Length(_)
        | OpKind::IndexPresent { .. }
        | OpKind::ArrayGet { .. }
        | OpKind::ArraySet { .. }
        | OpKind::Retain(_)
        | OpKind::Release(_)
        | OpKind::StringUnitAt { .. }
        | OpKind::GlobalGet(_)
        | OpKind::GlobalSet { .. }
        | OpKind::ConstNull
        | OpKind::ConstUndefined
        | OpKind::RefusedString
        | OpKind::CellReady { .. }
        | OpKind::ClosureStatic
        | OpKind::InstanceOf { .. }
        | OpKind::ViewOfClass { .. }
        | OpKind::FieldGet { .. }
        | OpKind::SharedFieldGet { .. }
        | OpKind::OpenFieldGet { .. }
        | OpKind::PromiseSubscribe { .. } => Effect::Nothing,
    }
}

fn add_test(tests: &mut Vec<Test>, test: Test) {
    const LIMIT: usize = 4;
    // Let both directions of an ordinary pair fit before same-field
    // two-node cycles compete for the last slot.
    let order = |test: Test| {
        let priority = match test {
            Test::Pair { field, back, .. } if field != back => 0,
            Test::SelfEdge(_) => 1,
            Test::Pair { .. } => 2,
        };
        (priority, test)
    };
    if let Err(at) = tests.binary_search_by_key(&order(test), |&other| order(other))
        && at < LIMIT
    {
        tests.insert(at, test);
        tests.truncate(LIMIT);
    }
}

fn storage(field: &super::Field) -> Slot {
    let (key, owner) = super::memory::field_storage(field);
    (key.clone(), owner)
}

fn may_reach_object(ty: &HirType) -> bool {
    ty.may_hold_a_reference() && !matches!(ty, HirType::Managed(super::ManagedType::String))
}
