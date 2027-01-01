//! Constant contents of fixed-layout fields, collected with the settled slots.

use rustc_hash::{FxHashMap, FxHashSet};

use super::StorageGroups;
use crate::hir::{Block, Callee, Func, HirType, JsText, ManagedType, OpKind, ValueId, operands_of};

type Group = usize;
type Slots = Vec<(u32, Group)>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Constant<'p> {
    Null,
    Undefined,
    Bool(bool),
    Float(u64),
    Int(i128),
    String(&'p JsText),
}

impl<'p> Constant<'p> {
    fn of(kind: &'p OpKind) -> Option<Self> {
        Some(match kind {
            OpKind::ConstNull => Self::Null,
            OpKind::ConstUndefined => Self::Undefined,
            OpKind::ConstBool(value) => Self::Bool(*value),
            // Comparing the bits keeps +0 and -0 distinct.
            OpKind::ConstFloat(value) => Self::Float(value.to_bits()),
            OpKind::ConstInt(value) => Self::Int(*value),
            OpKind::ConstString(value) => Self::String(value),
            _ => return None,
        })
    }

    fn emit(self) -> OpKind {
        match self {
            Self::Null => OpKind::ConstNull,
            Self::Undefined => OpKind::ConstUndefined,
            Self::Bool(value) => OpKind::ConstBool(value),
            Self::Float(bits) => OpKind::ConstFloat(f64::from_bits(bits)),
            Self::Int(value) => OpKind::ConstInt(value),
            Self::String(value) => OpKind::ConstString(value.clone()),
        }
    }
}

/// A missing entry has no writer yet. An unknown entry never becomes constant
/// again, even if a later writer supplies a literal.
#[derive(Default)]
pub(in crate::hir) struct Constants<'p> {
    stored: FxHashMap<Group, Option<Constant<'p>>>,
    reads: Vec<(usize, ValueId, Group)>,
    keyed_functions: FxHashSet<usize>,
    exposed_types: FxHashSet<&'p HirType>,
    receiver_stores: FxHashMap<&'p str, FxHashSet<Group>>,
    constructor_defaults: Vec<(&'p str, Slots)>,
    opaque_native: bool,
}

impl<'p> Constants<'p> {
    fn write(&mut self, group: Group, value: Option<Constant<'p>>) {
        let held = self.stored.entry(group).or_insert(value);
        if *held != value {
            *held = None;
        }
    }

    /// The implicit writer at allocation stops mattering for a slot once a
    /// direct store initializes it before its first possible observation.
    /// Track fresh references until their first other use or the end of their
    /// block. A constructor call discharges a slot only when its own entry
    /// stores to the receiver before exposing it or branching. Its ordinary
    /// and raising entries are proved separately.
    pub(in crate::hir) fn observe(
        &mut self,
        storage: &StorageGroups<'p>,
        func: &'p Func,
        function: usize,
        block: &'p Block,
        mut receiver: Option<ValueId>,
        mut settled: impl FnMut(&'p OpKind),
    ) {
        let mut unwritten = FxHashMap::<ValueId, Slots>::default();
        for &id in &block.ops {
            let op = func.value(id);
            settled(&op.kind);
            let initializing = self.observe_op(storage, func, function, id, &mut unwritten);
            if let Some(this) = receiver
                && Some(this) == initializing
                && let OpKind::FieldSet { field, .. } = op.kind
                && let Some(group) = group(storage, &func.value(this).ty, field)
            {
                self.receiver_stores
                    .entry(&func.name)
                    .or_default()
                    .insert(group);
            }
            if !unwritten.is_empty() || receiver.is_some() {
                for operand in operands_of(&op.kind) {
                    if Some(operand) == initializing {
                        continue;
                    }
                    if receiver == Some(operand) {
                        receiver = None;
                    }
                    if let Some(slots) = unwritten.remove(&operand) {
                        self.unwritten(slots);
                    }
                }
            }
        }
        for slots in unwritten.into_values() {
            self.unwritten(slots);
        }
    }

    /// Fixed-slot writes are explicit stores or arrive from outside the HIR.
    /// Computed keys, spread and Object.assign use field stores. Prototype and
    /// descriptor mutation on fixed layouts is refused in lowering, and
    /// reflection through an external call is covered by exposure.
    /// A generated JSON reader writes slots here with values from its
    /// input. External parsers and native calls can supply or mutate an entire
    /// layout and are covered by exposure and by the opaque producers below.
    fn observe_op(
        &mut self,
        storage: &StorageGroups<'p>,
        func: &'p Func,
        function: usize,
        id: ValueId,
        unwritten: &mut FxHashMap<ValueId, Slots>,
    ) -> Option<ValueId> {
        let op = func.value(id);
        match &op.kind {
            OpKind::ObjectNew { .. } => {
                if let Some(layout) = storage.layouts.of(&op.ty) {
                    let slots: Vec<_> = storage
                        .fields(layout)
                        .filter(|&(field, _)| {
                            can_hold_constant(
                                &storage.program.layouts[layout].fields[field as usize].ty,
                            )
                        })
                        .collect();
                    if !slots.is_empty() {
                        unwritten.insert(id, slots);
                    }
                }
            }
            OpKind::FieldSet {
                object,
                field,
                value,
            } => {
                if let Some(group) = group(storage, &func.value(*object).ty, *field) {
                    let stored = func.value(*value);
                    let constant = (&stored.ty == slot_type(storage, group))
                        .then(|| Constant::of(&stored.kind))
                        .flatten();
                    self.write(group, constant);
                }
                if let Some(slots) = unwritten.get_mut(object) {
                    slots.retain(|(slot, _)| slot != field);
                    if slots.is_empty() {
                        unwritten.remove(object);
                    }
                }
                return (*object != *value).then_some(*object);
            }
            OpKind::Call {
                callee: Callee::Direct(name),
                args,
                ..
            } if let Some((receiver, rest)) = args.split_first()
                && !rest.contains(receiver)
                && let Some(slots) = unwritten.remove(receiver) =>
            {
                self.constructor_defaults.push((name, slots));
            }
            OpKind::OpenFieldSet { arms, .. } => {
                for arm in arms {
                    let ty = HirType::Managed(ManagedType::Object(arm.ty));
                    if let Some(group) = group(storage, &ty, arm.field) {
                        self.write(group, None);
                    }
                }
            }
            OpKind::KeyIndex { .. } => {
                self.keyed_functions.insert(function);
            }
            OpKind::FieldGet { object, field } if can_hold_constant(&op.ty) => {
                if let Some(group) = group(storage, &func.value(*object).ty, *field)
                    && &op.ty == slot_type(storage, group)
                {
                    self.reads.push((function, id, group));
                }
            }
            _ => self.opaque(storage, func, id),
        }
        None
    }

    fn opaque(&mut self, storage: &StorageGroups<'p>, func: &'p Func, id: ValueId) {
        let op = func.value(id);
        match &op.kind {
            OpKind::Call {
                callee: Callee::Native(_),
                ..
            } => {
                // A native pointer can alias storage outside the typed ABI.
                self.opaque_native = true;
            }
            OpKind::FieldView { source, face, .. } => {
                for ty in [source, face] {
                    self.invalidate(storage, &HirType::Managed(ManagedType::Object(*ty)));
                }
            }
            OpKind::Erase { value, .. } => {
                // An unchecked unerase can introduce a second view of an
                // object. Protect the originating layout as well as the
                // destination: a write through the new view can reach either.
                let ty = &func.value(*value).ty;
                if ty.may_hold_a_reference() {
                    self.exposed_types.insert(ty);
                }
            }
            OpKind::Unerase { .. } if op.ty.may_hold_a_reference() => {
                // A cast can supply a layout indirectly through a container.
                self.exposed_types.insert(&op.ty);
            }
            OpKind::Convert(value) => {
                let from = &func.value(*value).ty;
                if from != &op.ty
                    && from.may_hold_a_reference()
                    && !prefix_cast(storage, from, &op.ty)
                {
                    self.exposed_types.extend([from, &op.ty]);
                }
            }
            // These operations transport existing references. Every other
            // object producer (including Unerase, host calls and missing
            // references) supplies an unknown instance of its result layout.
            OpKind::Param(_)
            | OpKind::BlockParam(_)
            | OpKind::GlobalGet(_)
            | OpKind::FieldGet { .. }
            | OpKind::SharedFieldGet { .. }
            | OpKind::OpenFieldGet { .. }
            | OpKind::ArrayGet { .. }
            | OpKind::Call {
                callee: Callee::Direct(_) | Callee::Virtual { .. } | Callee::Closure { .. },
                ..
            } => {}
            _ => self.invalidate(storage, &op.ty),
        }
    }

    fn unwritten(&mut self, slots: Slots) {
        for (_, group) in slots {
            self.write(group, None);
        }
    }

    fn invalidate(&mut self, storage: &StorageGroups<'_>, ty: &HirType) {
        if let Some(layout) = storage.layouts.of(ty) {
            for (_, group) in storage.fields(layout) {
                self.write(group, None);
            }
        }
    }

    pub(in crate::hir) fn known_groups(
        &self,
        storage: &StorageGroups<'p>,
        exposed: &FxHashSet<Group>,
        roots: crate::hir::reachable::Roots<'_>,
    ) -> FxHashSet<Group> {
        if self.opaque_native {
            return FxHashSet::default();
        }
        let defaults: FxHashSet<_> = self
            .constructor_defaults
            .iter()
            .flat_map(|(name, slots)| {
                let initialized = self.receiver_stores.get(name);
                slots.iter().filter_map(move |&(_, group)| {
                    (!initialized.is_some_and(|groups| groups.contains(&group))).then_some(group)
                })
            })
            .collect();
        let mut exposed_types = self.exposed_types.clone();
        if !matches!(roots, crate::hir::reachable::Roots::Entry(_)) {
            let program = storage.program;
            exposed_types.extend(
                program
                    .external_globals()
                    .iter()
                    .map(|&id| &program.globals[id as usize].ty),
            );
        }
        let opaque_groups: FxHashSet<_> =
            crate::hir::exposure::reachable_types(storage.program, &storage.layouts, exposed_types)
                .into_iter()
                .filter_map(|ty| storage.layouts.of(ty))
                .flat_map(|layout| storage.fields(layout).map(|(_, group)| group))
                .collect();
        self.stored
            .iter()
            .filter_map(|(&group, value)| {
                (value.is_some()
                    && !exposed.contains(&group)
                    && !opaque_groups.contains(&group)
                    && !defaults.contains(&group))
                .then_some(group)
            })
            .collect()
    }

    pub(in crate::hir) fn replacements(
        &self,
        known: &FxHashSet<Group>,
        program: &crate::hir::Program,
    ) -> Vec<(usize, ValueId, OpKind)> {
        let constant = |group: Group| {
            known
                .contains(&group)
                .then(|| self.stored[&group])
                .flatten()
        };
        let mut replacements = Vec::new();
        for reads in self.reads.chunk_by(|left, right| left.0 == right.0) {
            let function = reads[0].0;
            let keyed = if self.keyed_functions.contains(&function) {
                let constants: FxHashMap<_, _> = reads
                    .iter()
                    .filter_map(|&(_, id, group)| Some((id, constant(group)?)))
                    .collect();
                varying_arms(&program.funcs[function], &constants)
            } else {
                FxHashSet::default()
            };
            replacements.extend(reads.iter().filter_map(|&(func, id, group)| {
                if keyed.contains(&id) {
                    return None;
                }
                Some((func, id, constant(group)?.emit()))
            }));
        }
        replacements
    }
}

/// A keyed read is one operation. Where the arms disagree, keeping its loads
/// lets the native optimizer use one indexed load from an ordinary layout.
/// Uniform arms can substitute their value without changing the miss path.
fn varying_arms(func: &Func, constants: &FxHashMap<ValueId, Constant<'_>>) -> FxHashSet<ValueId> {
    let mut varying = FxHashSet::default();
    if constants.is_empty() {
        return varying;
    }
    for (arms, complete) in crate::hir::keyed_arms::field_reads(func) {
        let Some(first) = arms.first() else {
            continue;
        };
        let same = constants
            .get(first)
            .is_some_and(|first| arms.iter().all(|other| constants.get(other) == Some(first)));
        if !complete || !same {
            varying.extend(arms);
        }
    }
    varying
}

/// A prefix upcast names the same groups. Other conversions may introduce
/// another view of the bytes, including through an aliased container.
fn prefix_cast(storage: &StorageGroups<'_>, from: &HirType, to: &HirType) -> bool {
    storage
        .layouts
        .of(from)
        .zip(storage.layouts.of(to))
        .is_some_and(|(source, target)| {
            storage
                .fields(target)
                .all(|(field, group)| storage.of(source, field) == Some(group))
        })
}

fn slot_type<'p>(storage: &StorageGroups<'p>, group: Group) -> &'p HirType {
    let (layout, field) = storage.members(group)[0];
    &storage.program.layouts[layout].fields[field as usize].ty
}

fn can_hold_constant(ty: &HirType) -> bool {
    matches!(
        ty,
        HirType::Erased
            | HirType::Bool
            | HirType::Float { .. }
            | HirType::Int { .. }
            | HirType::Managed(_)
    )
}

pub(in crate::hir) fn group(
    storage: &StorageGroups<'_>,
    ty: &HirType,
    field: u32,
) -> Option<Group> {
    storage.of(storage.layouts.of(ty)?, field)
}
