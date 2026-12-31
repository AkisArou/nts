//! An element slot is an embedded owner with a movable payload address.

use super::{
    BTreeMap, BTreeSet, BodyEdit, Builder, CHILD, Callee, Edit, Func, HirType, Inputs, ManagedType,
    OWNER, Op, OpKind, Program, Sites, Storage, ValueId, borrows_stay_in_slots, operands_of,
    operands_of_terminator, preserves_holds, scalar, simplify,
};
use crate::hir::{ArrayFill, BlockId, bounds, holes, native};

type Bodies = BTreeMap<usize, BodyEdit>;

pub(super) fn plan(build: &mut Builder<'_>, program: &Program) -> Bodies {
    let input = Inputs::new(program);
    let mut bodies = Bodies::new();
    for (function, func) in program.funcs.iter().enumerate() {
        if func.frame.is_some() || func.async_result.is_some() {
            continue;
        }
        let live = func
            .blocks
            .iter()
            .flat_map(|block| block.ops.iter().copied())
            .collect::<BTreeSet<_>>();
        let mut edit = BodyEdit::default();
        for &array in &live {
            let allocation = func.value(array);
            let OpKind::ArrayNew {
                fill,
                length,
                region: None,
            } = allocation.kind
            else {
                continue;
            };
            let HirType::Managed(ManagedType::Array(element)) = &allocation.ty else {
                continue;
            };
            let Some(layout) = input.layouts.of(element) else {
                continue;
            };
            if !input.sealed_layout(layout)
                || (fill == ArrayFill::Holes && holes::constant_length(func, length) != Some(0))
                || !valid_payload(&program.layouts[layout].fields)
                || !charge(build, live.len())
            {
                continue;
            }
            let candidate = Candidate {
                func,
                array,
                layout,
                live: &live,
            };
            if let Some(rewritten) = candidate.place(build, &input, function, &edit) {
                edit = rewritten;
            }
        }
        if !edit.operations.is_empty() {
            bodies.insert(function, edit);
        }
    }
    bodies
}

fn valid_payload(fields: &[crate::hir::Field]) -> bool {
    !fields.is_empty()
        && fields.iter().all(|field| {
            matches!(
                field.ty,
                HirType::Bool
                    | HirType::Int {
                        bits: 8 | 16 | 32 | 64,
                        ..
                    }
                    | HirType::Float { bits: 32 | 64 }
            )
        })
}

fn charge(build: &mut Builder<'_>, work: usize) -> bool {
    if work > build.graph.work_limit.saturating_sub(build.graph.work) {
        return false;
    }
    build.graph.charge_many(work);
    true
}

struct Candidate<'a> {
    func: &'a Func,
    array: ValueId,
    layout: usize,
    live: &'a BTreeSet<ValueId>,
}

#[derive(Clone, Copy)]
struct Install {
    child: ValueId,
    index: Option<ValueId>,
    checked: bool,
}

#[derive(Default)]
struct Uses {
    installs: BTreeMap<ValueId, Install>,
    reads: BTreeSet<ValueId>,
}

impl Candidate<'_> {
    fn place(
        &self,
        build: &mut Builder<'_>,
        input: &Inputs<'_>,
        function: usize,
        existing: &BodyEdit,
    ) -> Option<BodyEdit> {
        let mut uses = self.array_uses()?;
        let children: BTreeSet<_> = uses
            .installs
            .values()
            .map(|install| install.child)
            .collect();
        if children.is_empty()
            || uses.reads.is_empty()
            || children
                .iter()
                .any(|&id| input.exact_object(self.func, id) != Some(self.layout))
        {
            return None;
        }
        for id in bounds::record_store_bounds(self.func, self.array)? {
            uses.installs.get_mut(&id)?.checked = false;
        }
        if !self.graph_owns_children(build, input, function, &children, &uses.reads) {
            return None;
        }
        // Projections can cross straight-line and control-flow edges as long
        // as their actual uses fit entirely between changes to the holder.
        if !borrows_stay_in_slots(
            self.func,
            &uses.reads,
            &mut |work| charge(build, work),
            |op| preserves_holds(self.func, op) || scalar_field_write(self.func, op),
        ) {
            return None;
        }
        let mut edit = existing.clone();
        let payload = self.extract_payloads(input, &uses, &children, &mut edit)?;
        self.rewrite(uses, &payload, &mut edit);
        Some(edit)
    }

    fn array_uses(&self) -> Option<Uses> {
        let mut uses = Uses::default();
        for &id in self.live {
            let op = self.func.value(id);
            if !operands_of(&op.kind).contains(&self.array) {
                continue;
            }
            match &op.kind {
                OpKind::ArrayGet { array, index, .. } if self.indexed(*array, *index) => {
                    uses.reads.insert(id);
                }
                OpKind::ArraySet {
                    array,
                    index,
                    value,
                    checked,
                } if self.indexed(*array, *index) && *value != self.array => {
                    uses.installs.insert(
                        id,
                        Install {
                            child: *value,
                            index: Some(*index),
                            checked: *checked,
                        },
                    );
                }
                OpKind::Call {
                    callee: Callee::External(name),
                    args,
                    ..
                } if name == "nts_array_push_ref"
                    && args.len() == 2
                    && args[0] == self.array
                    && args[1] != self.array =>
                {
                    uses.installs.insert(
                        id,
                        Install {
                            child: args[1],
                            index: None,
                            checked: true,
                        },
                    );
                }
                OpKind::Length(array) if *array == self.array => {}
                OpKind::IndexPresent { array, index } if self.indexed(*array, *index) => {}
                OpKind::Call {
                    callee: Callee::External(name),
                    args,
                    ..
                } if name == "nts_check_fn"
                    && args.len() == 2
                    && self.indexed(args[0], args[1]) => {}
                _ => return None,
            }
        }
        self.func
            .blocks
            .iter()
            .all(|block| !operands_of_terminator(&block.terminator).contains(&self.array))
            .then_some(uses)
    }

    fn indexed(&self, array: ValueId, index: ValueId) -> bool {
        array == self.array && index != array
    }

    fn graph_owns_children(
        &self,
        build: &mut Builder<'_>,
        input: &Inputs<'_>,
        function: usize,
        children: &BTreeSet<ValueId>,
        reads: &BTreeSet<ValueId>,
    ) -> bool {
        let work = build.operations.saturating_add(build.graph.objects.len());
        if !charge(build, work) {
            return false;
        }
        let members = Sites {
            owners: BTreeSet::from([(function, self.array)]),
            children: children.iter().map(|&id| (function, id)).collect(),
            owner_storage: Storage::Array,
        };
        let Some(roles) = members.roles(build) else {
            return false;
        };
        let aliases = Sites::values(build, &roles);
        if aliases.get(&(function, self.array)) != Some(&OWNER)
            || children.iter().chain(reads).any(|&id| {
                aliases.get(&(function, id)) != Some(&CHILD)
                    || input.layouts.of(&self.func.value(id).ty) != Some(self.layout)
            })
        {
            return false;
        }
        build.graph.slots.iter().all(|((owner, slot), &node)| {
            (roles[*owner] == OWNER && *slot == super::super::super::graph::Slot::Elements)
                || !build.graph.values[node]
                    .objects
                    .iter()
                    .any(|&object| roles[object] == CHILD)
                || removed_holder(build, input.program, *owner)
        })
    }

    fn extract_payloads(
        &self,
        input: &Inputs<'_>,
        uses: &Uses,
        children: &BTreeSet<ValueId>,
        edit: &mut BodyEdit,
    ) -> Option<BTreeMap<ValueId, Vec<ValueId>>> {
        let mut payloads = BTreeMap::new();
        let count = input.program.layouts[self.layout].fields.len();
        for block in crate::hir::verify::reverse_postorder(self.func) {
            let block = &self.func.blocks[block.0 as usize];
            let mut active = BTreeMap::new();
            for &id in &block.ops {
                if children.contains(&id) {
                    active.insert(id, vec![None; count]);
                    edit.operations.insert(id, Edit::Remove);
                    continue;
                }
                if let Some(install) = uses.installs.get(&id) {
                    let fields = active
                        .get(&install.child)
                        .or_else(|| payloads.get(&install.child))?;
                    if fields.iter().any(Option::is_none) {
                        return None;
                    }
                    continue;
                }
                self.child_use(input, uses, children, id, &mut active, edit)?;
            }
            if operands_of_terminator(&block.terminator)
                .iter()
                .any(|id| children.contains(id) || uses.reads.contains(id))
            {
                return None;
            }
            payloads.extend(active);
        }
        self.finish_payloads(uses, payloads)
    }

    fn child_use(
        &self,
        input: &Inputs<'_>,
        uses: &Uses,
        children: &BTreeSet<ValueId>,
        id: ValueId,
        active: &mut BTreeMap<ValueId, Vec<Option<ValueId>>>,
        edit: &mut BodyEdit,
    ) -> Option<()> {
        let op = self.func.value(id);
        match op.kind {
            OpKind::FieldSet {
                object,
                field,
                value,
            } if active.contains_key(&object) => {
                let ty = &input.program.layouts[self.layout]
                    .fields
                    .get(field as usize)?
                    .ty;
                if self.func.value(value).ty != *ty
                    || !self.initializes_before_install(object, id, uses)
                {
                    return None;
                }
                active.get_mut(&object)?[field as usize] = Some(value);
                edit.operations.insert(id, Edit::Remove);
                return Some(());
            }
            OpKind::Call {
                callee: Callee::Direct(ref name),
                ref args,
                ..
            } if args
                .first()
                .is_some_and(|receiver| active.contains_key(receiver)) =>
            {
                let (&receiver, rest) = args.split_first()?;
                let body = input.initializers.get(name.as_str())?;
                if !self.initializes_before_install(receiver, id, uses)
                    || rest.iter().any(|&arg| !scalar(&self.func.value(arg).ty))
                {
                    return None;
                }
                self.initializer(input, id, args, body, active.get_mut(&receiver)?, edit)?;
                edit.operations.insert(id, Edit::Remove);
                return Some(());
            }
            OpKind::FieldGet { object, field } if uses.reads.contains(&object) => {
                let ty = &input.program.layouts[self.layout]
                    .fields
                    .get(field as usize)?
                    .ty;
                if op.ty != *ty {
                    return None;
                }
                edit.operations
                    .insert(id, Edit::Replace(self.field(object, field, None)));
                return Some(());
            }
            OpKind::FieldSet {
                object,
                field,
                value,
            } if uses.reads.contains(&object) => {
                let ty = &input.program.layouts[self.layout]
                    .fields
                    .get(field as usize)?
                    .ty;
                if self.func.value(value).ty != *ty {
                    return None;
                }
                edit.operations
                    .insert(id, Edit::Replace(self.field(object, field, Some(value))));
                return Some(());
            }
            _ => {}
        }
        operands_of(&op.kind)
            .iter()
            .all(|operand| !children.contains(operand) && !uses.reads.contains(operand))
            .then_some(())
    }

    fn initializes_before_install(
        &self,
        child: ValueId,
        initializer: ValueId,
        uses: &Uses,
    ) -> bool {
        let block = self
            .func
            .blocks
            .iter()
            .find(|block| block.ops.contains(&initializer))
            .expect("placed record initializer");
        block
            .ops
            .iter()
            .take_while(|&&id| id != initializer)
            .all(|id| {
                uses.installs
                    .get(id)
                    .is_none_or(|install| install.child != child)
            })
    }

    fn initializer(
        &self,
        input: &Inputs<'_>,
        call: ValueId,
        args: &[ValueId],
        body: &Func,
        fields: &mut [Option<ValueId>],
        edit: &mut BodyEdit,
    ) -> Option<()> {
        let mut bindings = BTreeMap::new();
        for &id in &body.blocks[0].ops {
            let mut op = body.value(id).clone();
            let mapped = match op.kind {
                OpKind::Param(at) => *args.get(at as usize)?,
                OpKind::FieldSet { field, value, .. } => {
                    let ty = &input.program.layouts[self.layout]
                        .fields
                        .get(field as usize)?
                        .ty;
                    if body.value(value).ty != *ty {
                        return None;
                    }
                    *fields.get_mut(field as usize)? = Some(*bindings.get(&value)?);
                    continue;
                }
                _ => {
                    simplify::substitute(&mut op.kind, |source| bindings[&source]);
                    edit.insert_before(self.func, call, op)
                }
            };
            bindings.insert(id, mapped);
        }
        Some(())
    }

    fn finish_payloads(
        &self,
        uses: &Uses,
        payloads: BTreeMap<ValueId, Vec<Option<ValueId>>>,
    ) -> Option<BTreeMap<ValueId, Vec<ValueId>>> {
        for &child in payloads.keys() {
            // A record cannot be in two slots, even in one array or when a
            // loop contains just one syntactic installation.
            let stores = uses
                .installs
                .iter()
                .filter_map(|(&id, install)| (install.child == child).then_some(id))
                .collect::<BTreeSet<_>>();
            if !exclusive_installations(self.func, child, &stores) {
                return None;
            }
        }
        payloads
            .into_iter()
            .map(|(child, fields)| Some((child, fields.into_iter().collect::<Option<_>>()?)))
            .collect()
    }

    fn field(&self, slot: ValueId, field: u32, stored: Option<ValueId>) -> OpKind {
        OpKind::RecordField {
            array: self.array,
            slot,
            field,
            stored,
        }
    }

    fn rewrite(&self, uses: Uses, payload: &BTreeMap<ValueId, Vec<ValueId>>, edit: &mut BodyEdit) {
        let OpKind::ArrayNew { length, .. } = self.func.value(self.array).kind else {
            unreachable!()
        };
        edit.operations.insert(
            self.array,
            Edit::Replace(OpKind::ArrayNew {
                length,
                fill: ArrayFill::Record(self.layout),
                region: None,
            }),
        );
        for read in uses.reads {
            let OpKind::ArrayGet { index, checked, .. } = self.func.value(read).kind else {
                unreachable!()
            };
            edit.operations
                .insert(read, Edit::Replace(self.slot(index, checked, false)));
            edit.types.insert(read, pointer());
        }
        for (at, install) in uses.installs {
            let origin = self.func.value(at).origin.clone();
            let index = install.index.unwrap_or_else(|| {
                edit.insert_before(
                    self.func,
                    at,
                    Op {
                        kind: OpKind::Length(self.array),
                        ty: HirType::Int {
                            bits: 32,
                            signed: false,
                        },
                        origin: origin.clone(),
                    },
                )
            });
            let slot = edit.insert_before(
                self.func,
                at,
                Op {
                    kind: self.slot(index, install.checked, install.checked),
                    ty: pointer(),
                    origin: origin.clone(),
                },
            );
            for (field, &value) in payload[&install.child].iter().enumerate() {
                edit.insert_before(
                    self.func,
                    at,
                    Op {
                        kind: self.field(
                            slot,
                            u32::try_from(field).expect("HIR field index"),
                            Some(value),
                        ),
                        ty: HirType::Void,
                        origin: origin.clone(),
                    },
                );
            }
            let action = if install.index.is_none() {
                Edit::Replace(OpKind::Length(self.array))
            } else {
                Edit::Remove
            };
            edit.operations.insert(at, action);
        }
    }

    fn slot(&self, index: ValueId, checked: bool, grow: bool) -> OpKind {
        OpKind::RecordSlot {
            array: self.array,
            index,
            layout: self.layout,
            checked,
            grow,
        }
    }
}

fn scalar_field_write(func: &Func, op: &Op) -> bool {
    matches!(op.kind, OpKind::FieldSet { value, .. } if scalar(&func.value(value).ty))
}

fn pointer() -> HirType {
    HirType::NativePointer(native::Pointee::Void)
}

/// The field-placement rewrite has already removed these allocations and
/// verified that no use of the former holder remains.
fn removed_holder(build: &Builder<'_>, program: &Program, object: usize) -> bool {
    let Some(site) = build.graph.objects[object].site else {
        return false;
    };
    let allocation = &build.allocations[site];
    let function = &program.funcs[build.contexts[allocation.context].function];
    let value = ValueId(allocation.id.value);
    !function
        .blocks
        .iter()
        .any(|block| block.ops.contains(&value))
}

fn exclusive_installations(func: &Func, producer: ValueId, stores: &BTreeSet<ValueId>) -> bool {
    if let Some(&store) = stores.first()
        && stores.len() == 1
        && func
            .blocks
            .iter()
            .any(|block| block.ops.contains(&producer) && block.ops.contains(&store))
    {
        // The construction scan established their order in the block. The
        // block cannot run the store again without running the producer.
        return true;
    }
    for (index, block) in func.blocks.iter().enumerate() {
        for (at, id) in block.ops.iter().enumerate() {
            if !stores.contains(id) {
                continue;
            }
            let block = BlockId(u32::try_from(index).expect("HIR block index"));
            let mut pending = vec![(block, at + 1)];
            let mut seen = BTreeSet::new();
            while let Some((block, start)) = pending.pop() {
                if !seen.insert((block, start)) {
                    continue;
                }
                let body = &func.blocks[block.0 as usize];
                let end = body.ops[start..].iter().take_while(|&&id| id != producer);
                let mut stopped = start;
                for id in end {
                    if stores.contains(id) {
                        return false;
                    }
                    stopped += 1;
                }
                if stopped == body.ops.len() {
                    pending.extend(
                        body.terminator
                            .successors()
                            .into_iter()
                            .map(|next| (next, 0)),
                    );
                }
            }
        }
    }
    true
}
