//! A child whose identity is never observed can live as fields of its owner.
//! The solved memory graph supplies the possible allocation sites at reads.
//! A separate local witness pairs the *instances*: both producers and the
//! establishing stores execute together before the owner can be observed.

use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};

use super::{Builder, Storage};
use crate::hir::{
    BinOp, BlockId, Callee, EntryUnwind, Field, Func, HirType, ManagedType, Op, OpKind, Program,
    PropertyKey, Terminator, ValueId, fields::LayoutIndex, operands_of, operands_of_terminator,
    simplify,
};

mod arrays;

type Site = (usize, ValueId);

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Slot {
    owner: usize,
    field: u32,
    child: usize,
    back: Option<u32>,
}

#[derive(Clone, Copy)]
struct Construction {
    owner: ValueId,
    child: ValueId,
    link: ValueId,
    back: Option<ValueId>,
}

#[derive(Clone, Default)]
pub(in crate::hir) struct Plan {
    fields: Vec<LayoutEdit>,
    arrays: BTreeMap<usize, BodyEdit>,
}

#[derive(Clone)]
struct LayoutEdit {
    layout: usize,
    fields: Vec<Field>,
    bodies: BTreeMap<usize, BodyEdit>,
    child_layout: usize,
}

#[derive(Clone, Default)]
struct BodyEdit {
    operations: BTreeMap<ValueId, Edit>,
    types: BTreeMap<ValueId, HirType>,
    before: BTreeMap<ValueId, Vec<ValueId>>,
    extra: Vec<Op>,
}

#[derive(Clone)]
enum Edit {
    Keep,
    Remove,
    Replace(OpKind),
    Alias(ValueId),
    Initialize {
        receiver: ValueId,
        fields: Vec<Option<u32>>,
        body: Vec<(ValueId, Op)>,
    },
}

impl Plan {
    pub(super) fn is_empty(&self) -> bool {
        self.fields.is_empty() && self.arrays.is_empty()
    }

    pub(in crate::hir) fn apply(self, program: &mut Program) -> usize {
        let count = self.fields.len() + self.arrays.len();
        for edit in self.fields {
            program.layouts[edit.layout].fields = edit.fields;
            for (function, body) in edit.bodies {
                body.apply(&mut program.funcs[function]);
            }
        }
        for (function, body) in self.arrays {
            body.apply(&mut program.funcs[function]);
        }
        count
    }
}

impl BodyEdit {
    fn insert_before(&mut self, func: &Func, at: ValueId, op: Op) -> ValueId {
        let id = ValueId(
            u32::try_from(func.values.len() + self.extra.len()).expect("HIR operation index"),
        );
        self.extra.push(op);
        self.before.entry(at).or_default().push(id);
        id
    }

    fn apply(mut self, function: &mut Func) {
        function.values.append(&mut self.extra);
        let aliases: BTreeMap<_, _> = self
            .operations
            .iter()
            .filter_map(|(&id, edit)| {
                if let Edit::Alias(to) = edit {
                    Some((id, *to))
                } else {
                    None
                }
            })
            .collect();
        let resolve = |mut id| {
            while let Some(&next) = aliases.get(&id) {
                id = next;
            }
            id
        };
        let removed: BTreeSet<_> = self
            .operations
            .iter()
            .filter_map(|(&id, edit)| (!matches!(edit, Edit::Replace(_))).then_some(id))
            .collect();
        for block in &mut function.blocks {
            let operations = std::mem::take(&mut block.ops);
            for id in operations {
                if let Some(before) = self.before.remove(&id) {
                    block.ops.extend(before);
                }
                let operation = &mut function.values[id.0 as usize];
                if let Some(ty) = self.types.remove(&id) {
                    operation.ty = ty;
                }
                match self.operations.remove(&id) {
                    Some(Edit::Remove | Edit::Alias(_)) => continue,
                    Some(Edit::Replace(kind)) => operation.kind = kind,
                    Some(Edit::Initialize {
                        receiver,
                        fields,
                        body,
                    }) => {
                        let OpKind::Call { args, .. } = &operation.kind else {
                            unreachable!()
                        };
                        let args = args.clone();
                        insert_initializer(
                            receiver,
                            &fields,
                            body,
                            &args,
                            &mut function.values,
                            &mut block.ops,
                        );
                        continue;
                    }
                    Some(Edit::Keep) | None => {}
                }
                simplify::substitute(&mut operation.kind, resolve);
                block.ops.push(id);
            }
            simplify::substitute_terminator(&mut block.terminator, resolve);
        }
        verify_embedded_body(function, &removed);
        crate::hir::fold::constant_branches(function);
        crate::hir::dce::prune_unreachable(function);
        crate::hir::dce::eliminate(function);
        crate::hir::dce::merge_straight_lines(function);
    }
}

fn verify_embedded_body(func: &Func, removed: &BTreeSet<ValueId>) {
    // Neither a removed reference nor a raw slot address may reach an
    // unaccounted operand, including one introduced by a future HIR op.
    for block in &func.blocks {
        assert!(
            operands_of_terminator(&block.terminator)
                .into_iter()
                .all(|id| {
                    !removed.contains(&id)
                        && !matches!(func.value(id).kind, OpKind::RecordSlot { .. })
                })
        );
        for &id in &block.ops {
            let operation = &func.value(id).kind;
            for operand in operands_of(operation) {
                assert!(!removed.contains(&operand));
                if let OpKind::RecordSlot { array, .. } = func.value(operand).kind {
                    assert!(matches!(operation, OpKind::RecordField {
                        array: owner, slot, stored, ..
                    } if *owner == array && *slot == operand && *stored != Some(operand)));
                }
            }
        }
    }
}

fn insert_initializer(
    receiver: ValueId,
    fields: &[Option<u32>],
    body: Vec<(ValueId, Op)>,
    args: &[ValueId],
    values: &mut Vec<Op>,
    operations: &mut Vec<ValueId>,
) {
    let mut bindings = BTreeMap::new();
    for (old, mut op) in body {
        if let OpKind::Param(at) = op.kind {
            bindings.insert(old, if at == 0 { receiver } else { args[at as usize] });
            continue;
        }
        if let OpKind::FieldSet { field, .. } = &mut op.kind {
            let Some(target) = fields[*field as usize] else {
                continue;
            };
            *field = target;
        }
        simplify::substitute(&mut op.kind, |source| bindings[&source]);
        let id = ValueId(u32::try_from(values.len()).expect("HIR operation index"));
        values.push(op);
        operations.push(id);
        bindings.insert(old, id);
    }
}

struct Inputs<'a> {
    program: &'a Program,
    layouts: LayoutIndex,
    initializers: BTreeMap<&'a str, &'a Func>,
}

impl<'a> Inputs<'a> {
    fn new(program: &'a Program) -> Self {
        Self {
            program,
            layouts: LayoutIndex::build(program),
            initializers: program
                .funcs
                .iter()
                .filter(|func| initializer(func))
                .map(|func| (func.name.as_str(), func))
                .collect(),
        }
    }

    fn exact_object(&self, func: &Func, id: ValueId) -> Option<usize> {
        let op = func.value(id);
        matches!(
            op.kind,
            OpKind::ObjectNew {
                frame: false,
                region: None
            }
        )
        .then(|| self.layouts.of(&op.ty))
        .flatten()
    }

    fn sealed_layout(&self, at: usize) -> bool {
        let row = &self.program.layouts[at];
        !row.is_intrinsic(self.program)
            && row
                .types
                .iter()
                .all(|ty| !self.program.cast_faces.contains(ty))
            && row.base.is_none()
            && row.interfaces.is_empty()
            && row.methods.is_empty()
            && self.program.layouts.iter().all(|other| {
                other
                    .base
                    .is_none_or(|ty| self.layouts.of_class(ty) != Some(at))
            })
    }
}

fn scalar(ty: &HirType) -> bool {
    matches!(
        ty,
        HirType::Bool | HirType::Int { .. } | HirType::Float { .. }
    )
}

fn unobservable(func: &Func, op: &Op) -> bool {
    match op.kind {
        OpKind::ConstNull | OpKind::ConstInt(_) | OpKind::ConstFloat(_) | OpKind::ConstBool(_) => {
            true
        }
        OpKind::Convert(_) | OpKind::Unary { .. } | OpKind::Binary { .. } => {
            scalar(&op.ty)
                && operands_of(&op.kind)
                    .iter()
                    .all(|&id| scalar(&func.value(id).ty))
        }
        _ => false,
    }
}

/// A direct initializer is only parameter binding, numeric work and stores
/// into its own receiver. In particular it cannot publish or inspect it.
fn initializer(func: &Func) -> bool {
    if !func.initializes_receiver || func.exported || func.raises || func.validation.is_some() {
        return false;
    }
    let [block] = func.blocks.as_slice() else {
        return false;
    };
    let Some(receiver) = block
        .ops
        .iter()
        .copied()
        .find(|&id| matches!(func.value(id).kind, OpKind::Param(0)))
    else {
        return false;
    };
    matches!(block.terminator, Terminator::Return(None))
        && block.ops.iter().all(|&id| {
            let op = func.value(id);
            match op.kind {
                OpKind::Param(_) => true,
                OpKind::FieldSet { object, value, .. } => object == receiver && value != receiver,
                _ => unobservable(func, op),
            }
        })
}

fn initializers_are_local(
    input: &Inputs<'_>,
    func: &Func,
    ops: &[ValueId],
    construction: Construction,
) -> bool {
    ops.iter().all(|&id| {
        if [construction.owner, construction.child, construction.link].contains(&id)
            || construction.back == Some(id)
        {
            return true;
        }
        let op = func.value(id);
        match &op.kind {
            OpKind::Call {
                callee: Callee::Direct(name),
                args,
                ..
            } => {
                args.first()
                    .is_some_and(|id| *id == construction.owner || *id == construction.child)
                    && args
                        .iter()
                        .skip(1)
                        .all(|id| *id != construction.owner && *id != construction.child)
                    && input.initializers.contains_key(name.as_str())
            }
            OpKind::FieldSet { object, value, .. } => {
                (*object == construction.owner || *object == construction.child)
                    && *value != construction.owner
                    && *value != construction.child
            }
            _ => unobservable(func, op),
        }
    })
}

fn constructions(input: &Inputs<'_>) -> BTreeMap<Slot, BTreeMap<Site, Construction>> {
    let mut by_slot = BTreeMap::<_, BTreeMap<_, _>>::new();
    for (function, func) in input.program.funcs.iter().enumerate() {
        if func.frame.is_some() || func.async_result.is_some() {
            continue;
        }
        for block in &func.blocks {
            let places: BTreeMap<_, _> = block
                .ops
                .iter()
                .enumerate()
                .map(|(i, &id)| (id, i))
                .collect();
            let links: BTreeMap<_, _> = block
                .ops
                .iter()
                .filter_map(|&id| {
                    let OpKind::FieldSet {
                        object,
                        field,
                        value,
                    } = func.value(id).kind
                    else {
                        return None;
                    };
                    input.exact_object(func, object)?;
                    input.exact_object(func, value)?;
                    places.get(&object)?;
                    places.get(&value)?;
                    Some(((object, value), (id, field)))
                })
                .collect();
            for ((owner, child), (link, field)) in &links {
                if places[owner] >= places[child] {
                    continue;
                }
                let back = links.get(&(*child, *owner)).copied();
                let last = back.map_or(places[link], |(id, _)| places[link].max(places[&id]));
                let found = Construction {
                    owner: *owner,
                    child: *child,
                    link: *link,
                    back: back.map(|(id, _)| id),
                };
                if !initializers_are_local(input, func, &block.ops[places[owner]..=last], found) {
                    continue;
                }
                let slot = Slot {
                    owner: input.exact_object(func, *owner).expect("owner allocation"),
                    field: *field,
                    child: input.exact_object(func, *child).expect("child allocation"),
                    back: back.map(|(_, field)| field),
                };
                by_slot
                    .entry(slot)
                    .or_default()
                    .insert((function, *owner), found);
            }
        }
    }
    by_slot
}

const OWNER: u8 = 1;
const CHILD: u8 = 2;
const OTHER: u8 = 4;

struct Sites {
    owners: BTreeSet<Site>,
    children: BTreeSet<Site>,
    owner_storage: Storage,
}

impl Sites {
    fn roles(&self, build: &Builder<'_>) -> Option<Vec<u8>> {
        let mut roles = Vec::with_capacity(build.graph.objects.len());
        for (index, object) in build.graph.objects.iter().enumerate() {
            let role = object.site.map_or(OTHER, |site| {
                let at = &build.allocations[site];
                let key = (build.contexts[at.context].function, ValueId(at.id.value));
                if at.id.storage == self.owner_storage && self.owners.contains(&key) {
                    OWNER
                } else if at.id.storage == Storage::Object && self.children.contains(&key) {
                    CHILD
                } else {
                    OTHER
                }
            });
            if role != OTHER && (object.open || build.graph.is_widened(index)) {
                return None;
            }
            roles.push(role);
        }
        Some(roles)
    }

    fn values(build: &Builder<'_>, roles: &[u8]) -> BTreeMap<Site, u8> {
        let mut result = BTreeMap::new();
        for context in &build.contexts {
            for (&id, &node) in &context.values {
                let role = build.graph.values[node]
                    .objects
                    .iter()
                    .fold(0, |seen, &object| seen | roles[object]);
                *result.entry((context.function, id)).or_default() |= role;
            }
        }
        result
    }
}

struct Payload {
    fields: Vec<Field>,
    owner: Vec<Option<u32>>,
    child: Vec<Option<u32>>,
}

impl Payload {
    fn new(input: &Inputs<'_>, slot: Slot) -> Option<Self> {
        let owner = &input.program.layouts[slot.owner].fields;
        let child = &input.program.layouts[slot.child].fields;
        let forward = owner.get(slot.field as usize)?;
        if input.layouts.of(&forward.ty) != Some(slot.child) {
            return None;
        }
        if let Some(back) = slot.back
            && (input.layouts.of(&child.get(back as usize)?.ty) != Some(slot.owner)
                || (slot.owner == slot.child && slot.field == back))
        {
            return None;
        }
        let mut fields = Vec::new();
        let mut owner_indices = Vec::new();
        for (index, field) in owner.iter().enumerate() {
            let index = u32::try_from(index).ok()?;
            let link =
                index == slot.field || (slot.owner == slot.child && slot.back == Some(index));
            owner_indices.push((!link).then(|| push_field(&mut fields, field.clone())));
        }
        let mut child_indices = Vec::new();
        for (index, field) in child.iter().enumerate() {
            let index = u32::try_from(index).ok()?;
            if slot.back == Some(index) || (slot.owner == slot.child && index == slot.field) {
                child_indices.push(None);
                continue;
            }
            if !scalar(&field.ty) {
                return None;
            }
            let mut field = field.clone();
            // The child has no JavaScript field at this address on the owner.
            field.name = PropertyKey::Private(format!("#embedded:{}:{index}", slot.field));
            field.declared_by = None;
            child_indices.push(Some(push_field(&mut fields, field)));
        }
        Some(Self {
            fields,
            owner: owner_indices,
            child: child_indices,
        })
    }
}

fn push_field(fields: &mut Vec<Field>, field: Field) -> u32 {
    let index = u32::try_from(fields.len()).expect("HIR field index");
    fields.push(field);
    index
}

pub(super) fn plan(build: &mut Builder<'_>) -> Plan {
    let program = build.program;
    if program.entry_unwind != Some(EntryUnwind::Terminal)
        || build.graph.failure.is_some()
        || !program.foreign.is_empty()
        || build.foreign_counts.is_present()
    {
        return Plan::default();
    }
    let input = Inputs::new(program);
    let groups = constructions(&input);
    let mut edits = Vec::<LayoutEdit>::new();
    for (slot, sites) in groups {
        if edits.iter().any(|edit| {
            [edit.layout, edit.child_layout].contains(&slot.owner)
                || [edit.layout, edit.child_layout].contains(&slot.child)
        }) {
            continue;
        }
        let work = build.operations.saturating_add(build.graph.objects.len());
        if work > build.graph.work_limit.saturating_sub(build.graph.work) {
            break;
        }
        build.graph.charge_many(work);
        if let Some(edit) = layout_edit(build, &input, slot, &sites) {
            edits.push(edit);
        }
    }
    let projected = (!edits.is_empty()).then(|| {
        let mut projected = program.clone();
        Plan {
            fields: edits.clone(),
            arrays: BTreeMap::new(),
        }
        .apply(&mut projected);
        projected
    });
    let arrays = arrays::plan(build, projected.as_ref().unwrap_or(program));
    Plan {
        fields: edits,
        arrays,
    }
}

fn layout_edit(
    build: &mut Builder<'_>,
    input: &Inputs<'_>,
    slot: Slot,
    sites: &BTreeMap<Site, Construction>,
) -> Option<LayoutEdit> {
    if !input.sealed_layout(slot.owner) || !input.sealed_layout(slot.child) {
        return None;
    }
    let members = Sites {
        owners: sites.keys().copied().collect(),
        owner_storage: Storage::Object,
        children: sites
            .iter()
            .map(|(&(function, _), site)| (function, site.child))
            .collect(),
    };
    if members.children.len() != members.owners.len()
        || !members.owners.is_disjoint(&members.children)
    {
        return None;
    }
    let roles = members.roles(build)?;
    let forward = &build.field_slots[slot.owner][slot.field as usize];
    let mentions_child = |node: super::Node| {
        build.graph.values[node]
            .objects
            .iter()
            .any(|&object| roles[object] == CHILD)
    };
    if build.graph.slots.iter().any(|((owner, field), &node)| {
        mentions_child(node) && (roles[*owner] != OWNER || field != forward)
    }) {
        return None;
    }
    let aliases = Sites::values(build, &roles);
    let payload = Payload::new(input, slot)?;
    let mut bodies = BTreeMap::new();
    for (function, func) in input.program.funcs.iter().enumerate() {
        let local = sites
            .range((function, ValueId(0))..=(function, ValueId(u32::MAX)))
            .map(|(_, site)| *site)
            .collect::<Vec<_>>();
        let query = Uses {
            input,
            slot,
            payload: &payload,
            function,
            func,
            aliases: &aliases,
        };
        let body = query.check(&local, &mut |work| {
            if work > build.graph.work_limit.saturating_sub(build.graph.work) {
                return false;
            }
            build.graph.charge_many(work)
        })?;
        if !body.operations.is_empty() {
            bodies.insert(function, body);
        }
    }
    Some(LayoutEdit {
        layout: slot.owner,
        child_layout: slot.child,
        fields: payload.fields,
        bodies,
    })
}

/// A projection may be consumed where the owner still holds the child. In
/// particular a local child load must not keep an old array element alive
/// across replacement by silently turning the load into an owned parent.
fn borrows_stay_in_slots(
    func: &Func,
    projections: &BTreeSet<ValueId>,
    charge: &mut dyn FnMut(usize) -> bool,
    preserves: impl Fn(&Op) -> bool,
) -> bool {
    if projections.is_empty() {
        return true;
    }
    let Ok(flow) = crate::hir::liveness::analyze_limited(func, charge) else {
        return false;
    };
    for (index, block) in func.blocks.iter().enumerate() {
        let block_id = BlockId(u32::try_from(index).expect("HIR block index"));
        let mut live: BTreeSet<_> = flow
            .live_out(block_id)
            .iter()
            .copied()
            .chain(operands_of_terminator(&block.terminator))
            .filter(|value| projections.contains(value))
            .collect();
        for &id in block.ops.iter().rev() {
            live.remove(&id);
            let op = func.value(id);
            if !live.is_empty() && !preserves(op) {
                return false;
            }
            live.extend(
                operands_of(&op.kind)
                    .into_iter()
                    .filter(|value| projections.contains(value)),
            );
        }
    }
    true
}

fn preserves_holds(func: &Func, op: &Op) -> bool {
    unobservable(func, op)
        || matches!(
            op.kind,
            OpKind::Param(_)
                | OpKind::BlockParam(_)
                | OpKind::FieldGet { .. }
                | OpKind::GlobalGet(_)
                | OpKind::ArrayGet { .. }
                | OpKind::Length(_)
                | OpKind::IndexPresent { .. }
                | OpKind::Binary {
                    op: BinOp::Eq | BinOp::Ne,
                    ..
                }
        )
}

struct Uses<'a> {
    input: &'a Inputs<'a>,
    slot: Slot,
    payload: &'a Payload,
    function: usize,
    func: &'a Func,
    aliases: &'a BTreeMap<Site, u8>,
}

impl Uses<'_> {
    fn layout(&self, id: ValueId) -> Option<usize> {
        self.input.layouts.of(&self.func.value(id).ty)
    }

    fn role(&self, id: ValueId) -> u8 {
        self.aliases
            .get(&(self.function, id))
            .copied()
            .unwrap_or_default()
    }

    fn owner_array(&self, id: ValueId) -> bool {
        matches!(&self.func.value(id).ty, HirType::Managed(ManagedType::Array(element))
            if self.input.layouts.of(element) == Some(self.slot.owner))
    }

    fn local_owner_array(&self, id: ValueId) -> bool {
        self.owner_array(id)
            && matches!(self.func.value(id).kind, OpKind::ArrayNew { fill, length, .. }
                if fill.dense() || matches!(self.func.value(length).kind, OpKind::ConstInt(0)))
    }

    fn tracked(&self, id: ValueId) -> bool {
        self.role(id) & (OWNER | CHILD) != 0
            || self.layout(id) == Some(self.slot.owner)
            || self.owner_array(id)
    }

    fn check(
        &self,
        constructions: &[Construction],
        charge: &mut dyn FnMut(usize) -> bool,
    ) -> Option<BodyEdit> {
        let mut edit = BodyEdit::default();
        let mut children = BTreeMap::new();
        let mut fresh = BTreeSet::new();
        for construction in constructions {
            fresh.insert(construction.owner);
            children.insert(construction.child, construction.owner);
            edit.operations.insert(construction.child, Edit::Remove);
            edit.operations.insert(construction.link, Edit::Remove);
            if let Some(back) = construction.back {
                edit.operations.insert(back, Edit::Remove);
            }
        }
        let fresh_uses = self.fresh_uses(constructions);
        for id in self
            .func
            .blocks
            .iter()
            .flat_map(|block| &block.ops)
            .copied()
        {
            let op = self.func.value(id);
            if let OpKind::FieldGet { object, field } = op.kind
                && field == self.slot.field
                && self.layout(object) == Some(self.slot.owner)
                && self.role(object) == OWNER
            {
                if self.role(id) != CHILD {
                    return None;
                }
                children.insert(id, object);
                edit.operations.insert(id, Edit::Remove);
            }
        }
        let loaded: BTreeSet<_> = children
            .keys()
            .copied()
            .filter(|&id| matches!(self.func.value(id).kind, OpKind::FieldGet { .. }))
            .collect();
        if !borrows_stay_in_slots(self.func, &loaded, charge, |op| {
            preserves_holds(self.func, op)
        }) {
            return None;
        }
        let backs: BTreeSet<_> = self
            .func
            .blocks
            .iter()
            .flat_map(|block| &block.ops)
            .copied()
            .filter(|&id| {
                matches!(self.func.value(id).kind, OpKind::FieldGet { object, field }
                if self.slot.back == Some(field) && children.contains_key(&object))
            })
            .collect();
        for block in &self.func.blocks {
            for id in block.ops.iter().copied() {
                if let Entry::Vacant(entry) = edit.operations.entry(id) {
                    let action = self.operation(id, &children, &backs, &fresh, &fresh_uses)?;
                    if !matches!(action, Edit::Keep) {
                        entry.insert(action);
                    }
                }
            }
            if operands_of_terminator(&block.terminator)
                .into_iter()
                .any(|id| {
                    self.role(id) & CHILD != 0
                        || children.contains_key(&id)
                        || (matches!(block.terminator, Terminator::Return(_)) && self.tracked(id))
                })
            {
                return None;
            }
        }
        Some(edit)
    }

    fn fresh_uses(&self, constructions: &[Construction]) -> BTreeSet<(ValueId, ValueId)> {
        let mut uses = BTreeSet::new();
        let first = constructions
            .iter()
            .map(|site| (site.owner, *site))
            .collect::<BTreeMap<_, _>>();
        // Discovery already established that each sequence is in one block.
        for block in &self.func.blocks {
            let mut active = Vec::new();
            for id in block.ops.iter().copied() {
                if let Some(&site) = first.get(&id) {
                    active.push(site);
                }
                active.retain(|site| site.link != id && site.back != Some(id));
                for site in &active {
                    uses.insert((id, site.owner));
                    uses.insert((id, site.child));
                }
            }
        }
        uses
    }

    fn operation(
        &self,
        id: ValueId,
        children: &BTreeMap<ValueId, ValueId>,
        backs: &BTreeSet<ValueId>,
        fresh: &BTreeSet<ValueId>,
        fresh_uses: &BTreeSet<(ValueId, ValueId)>,
    ) -> Option<Edit> {
        let op = self.func.value(id);
        match &op.kind {
            OpKind::FieldGet { object, .. } | OpKind::FieldSet { object, .. }
                if self.tracked(*object) || children.contains_key(object) =>
            {
                self.field(id, *object, children, fresh_uses)
            }
            OpKind::ObjectNew { .. } if self.layout(id) == Some(self.slot.owner) => {
                fresh.contains(&id).then_some(Edit::Keep)
            }
            OpKind::Call {
                callee: Callee::Direct(name),
                args,
                ..
            } if args.first().is_some_and(|id| self.tracked(*id)) => self.call(
                name,
                args,
                children,
                fresh,
                fresh_uses.contains(&(id, args[0])),
            ),
            OpKind::Binary {
                op: compare @ (BinOp::Eq | BinOp::Ne),
                lhs,
                rhs,
            } if children.contains_key(lhs)
                || backs.contains(lhs)
                || children.contains_key(rhs)
                || backs.contains(rhs) =>
            {
                let other = if children.contains_key(lhs) || backs.contains(lhs) {
                    *rhs
                } else {
                    *lhs
                };
                matches!(self.func.value(other).kind, OpKind::ConstNull)
                    .then_some(Edit::Replace(OpKind::ConstBool(*compare == BinOp::Ne)))
            }
            OpKind::ArrayGet { array, .. }
            | OpKind::IndexPresent { array, .. }
            | OpKind::Length(array)
                if self.local_owner_array(*array) =>
            {
                Some(Edit::Keep)
            }
            OpKind::ArraySet { array, value, .. }
                if self.local_owner_array(*array) && self.role(*value) == OWNER =>
            {
                Some(Edit::Keep)
            }
            OpKind::Call {
                callee: Callee::External(name),
                args,
                ..
            } if name == "nts_array_push_ref"
                && matches!(args.as_slice(), [array, value]
                        if self.local_owner_array(*array) && self.role(*value) == OWNER) =>
            {
                Some(Edit::Keep)
            }
            OpKind::Call {
                callee: Callee::External(name),
                args,
                ..
            } if matches!(name.as_str(), "nts_check_fn" | "nts_check_or_grow_fn")
                && matches!(args.as_slice(), [array, index] if self.local_owner_array(*array)
                        && scalar(&self.func.value(*index).ty)) =>
            {
                Some(Edit::Keep)
            }
            OpKind::SharedFieldGet { arms, .. }
                if arms
                    .iter()
                    .any(|ty| self.input.layouts.of_class(*ty) == Some(self.slot.owner)) =>
            {
                None
            }
            OpKind::OpenFieldGet { arms, .. } | OpKind::OpenFieldSet { arms, .. }
                if arms
                    .iter()
                    .any(|arm| self.input.layouts.of_class(arm.ty) == Some(self.slot.owner)) =>
            {
                None
            }
            _ => operands_of(&op.kind)
                .into_iter()
                .all(|id| !self.tracked(id) && !children.contains_key(&id))
                .then_some(Edit::Keep),
        }
    }

    fn field(
        &self,
        id: ValueId,
        object: ValueId,
        children: &BTreeMap<ValueId, ValueId>,
        fresh_uses: &BTreeSet<(ValueId, ValueId)>,
    ) -> Option<Edit> {
        let op = self.func.value(id);
        let (field, stored) = match op.kind {
            OpKind::FieldGet { field, .. } => (field, None),
            OpKind::FieldSet { field, value, .. } => (field, Some(value)),
            _ => unreachable!(),
        };
        if stored.is_some_and(|value| {
            self.tracked(value) && !matches!(self.func.value(value).kind, OpKind::ConstNull)
        }) {
            return None;
        }
        if let Some(&owner) = children.get(&object) {
            if stored.is_none() && self.slot.back == Some(field) {
                return Some(Edit::Alias(owner));
            }
            return self.remap(
                owner,
                field,
                stored,
                &self.payload.child,
                fresh_uses.contains(&(id, object)),
            );
        }
        // A shared initializer may have been called on both roles. The calls
        // to initialize a child are replaced at their call sites.
        let initializer_receiver = self
            .input
            .initializers
            .contains_key(self.func.name.as_str())
            && matches!(self.func.value(object).kind, OpKind::Param(0));
        if self.layout(object) != Some(self.slot.owner) {
            return (initializer_receiver && self.layout(object) == Some(self.slot.child))
                .then_some(Edit::Keep);
        }
        if !initializer_receiver && self.role(object) != OWNER {
            return None;
        }
        self.remap(
            object,
            field,
            stored,
            &self.payload.owner,
            initializer_receiver || fresh_uses.contains(&(id, object)),
        )
    }

    fn remap(
        &self,
        object: ValueId,
        field: u32,
        stored: Option<ValueId>,
        indices: &[Option<u32>],
        initializing: bool,
    ) -> Option<Edit> {
        let Some(field) = *indices.get(field as usize)? else {
            return (initializing
                && stored.is_some_and(|value| {
                    matches!(self.func.value(value).kind, OpKind::ConstNull)
                }))
            .then_some(Edit::Remove);
        };
        Some(Edit::Replace(match stored {
            Some(value) => OpKind::FieldSet {
                object,
                field,
                value,
            },
            None => OpKind::FieldGet { object, field },
        }))
    }

    fn call(
        &self,
        name: &str,
        args: &[ValueId],
        children: &BTreeMap<ValueId, ValueId>,
        fresh: &BTreeSet<ValueId>,
        initializing: bool,
    ) -> Option<Edit> {
        let body = self.input.initializers.get(name)?;
        let (&receiver, rest) = args.split_first()?;
        if !initializing
            || !body.initializes_receiver
            || rest
                .iter()
                .any(|&id| self.tracked(id) || children.contains_key(&id))
        {
            return None;
        }
        let Some(&owner) = children.get(&receiver) else {
            return fresh.contains(&receiver).then_some(Edit::Keep);
        };
        let operations = &body.blocks[0].ops;
        for &id in operations {
            if let OpKind::FieldSet { field, value, .. } = body.value(id).kind
                && self.payload.child.get(field as usize)?.is_none()
                && !matches!(body.value(value).kind, OpKind::ConstNull)
            {
                return None;
            }
        }
        Some(Edit::Initialize {
            receiver: owner,
            fields: self.payload.child.clone(),
            body: operations
                .iter()
                .map(|&id| (id, body.value(id).clone()))
                .collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unknown_observer_cannot_receive_an_embedded_child() {
        let owner = ValueId(0);
        let child = ValueId(1);
        let number = ValueId(2);
        let observe = |argument| OpKind::Call {
            callee: Callee::External("observe_weakly".into()),
            args: vec![argument],
            frame: None,
        };
        let func = super::super::tests::function(
            "observe".to_owned(),
            vec![
                OpKind::Param(0),
                OpKind::FieldGet {
                    object: owner,
                    field: 0,
                },
                OpKind::ConstInt(0),
                observe(child),
                observe(number),
            ],
        );
        let program = Program::default();
        let inputs = Inputs::new(&program);
        let examiner = Uses {
            input: &inputs,
            slot: Slot {
                owner: 0,
                field: 0,
                child: 1,
                back: None,
            },
            payload: &Payload {
                fields: vec![],
                owner: vec![],
                child: vec![],
            },
            function: 0,
            func: &func,
            aliases: &BTreeMap::from([((0, child), CHILD)]),
        };
        let children = BTreeMap::from([(child, owner)]);
        let apply = |id| {
            examiner.operation(
                id,
                &children,
                &BTreeSet::new(),
                &BTreeSet::new(),
                &BTreeSet::new(),
            )
        };
        assert!(apply(ValueId(3)).is_none());
        assert!(matches!(apply(ValueId(4)), Some(Edit::Keep)));
    }
}
