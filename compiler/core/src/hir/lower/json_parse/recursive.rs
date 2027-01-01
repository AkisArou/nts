//! Stack-safe typed readers. Opening a container validates its shape, allocates
//! its final representation, then schedules the stores that fill it. The
//! driver takes one store at a time, so children are filled before their next
//! sibling. A variable-length container schedules one continuation, regardless
//! of its width. Only the recursive reader graph has this calling convention.

use nts_semantic_schema::TypeId;

use super::{ENTRY, Kind, Reading, Shape, json_param, plan::Slot, table_of};
use crate::hir::{
    BinOp, BlockId, HirType, ManagedType, OpKind, Terminator, ValueId,
    lower::{FuncBuilder, NodeId, Origin, Param},
};

#[derive(Debug)]
pub(super) struct Machine {
    steps: Vec<Opening>,
}

#[derive(Debug)]
struct Opening {
    name: String,
    shape: Shape,
    first_store: u32,
}

impl Machine {
    pub(super) fn new(readers: Vec<(String, Shape)>) -> Self {
        let mut first_store = 0;
        let steps = readers
            .into_iter()
            .map(|(name, shape)| {
                let count = match &shape {
                    Shape::Object { members, .. } => members.len(),
                    Shape::Tuple { positions, .. } => positions.len(),
                    Shape::Array { .. } | Shape::Table { .. } => 1,
                    _ => unreachable!("only containers have opening steps"),
                };
                let step = Opening {
                    name,
                    shape,
                    first_store,
                };
                first_store += u32::try_from(count).expect("one store per type member");
                step
            })
            .collect();
        Self { steps }
    }

    pub(super) fn names(&self) -> impl Iterator<Item = &str> {
        self.steps.iter().map(|step| step.name.as_str())
    }

    pub(super) fn observed_layout(&self, step: usize) -> Option<TypeId> {
        match &self.steps[step].shape {
            Shape::Object {
                ty, listed: true, ..
            } => Some(*ty),
            _ => None,
        }
    }

    pub(super) fn returns(&self, step: usize) -> HirType {
        self.steps[step].returns()
    }
}

impl Opening {
    fn returns(&self) -> HirType {
        match &self.shape {
            Shape::Object { ty, .. } => HirType::Managed(ManagedType::Object(*ty)),
            Shape::Array { have, .. } => {
                HirType::Managed(ManagedType::Array(Box::new(have.clone())))
            }
            Shape::Table { have, .. } => HirType::Managed(table_of(have)),
            Shape::Tuple { have, .. } => have.clone(),
            _ => unreachable!("only containers have opening steps"),
        }
    }
}

/// One reference and a fixed record of numbers per pending store. The stack
/// owns the references until the driver pops them.
#[derive(Clone, Copy)]
pub(super) struct WorkStack {
    parents: ValueId,
    positions: ValueId,
}

impl WorkStack {
    pub(super) fn arguments(self) -> [ValueId; 2] {
        [self.parents, self.positions]
    }
}

#[derive(Clone, Copy)]
struct Store {
    parent: ValueId,
    at: ValueId,
    /// The array index or the dictionary's end. A fixed slot needs neither.
    position: ValueId,
}

impl FuncBuilder<'_> {
    pub(super) fn json_stack_params(
        &mut self,
        params: &mut Vec<Param>,
        origin: &Origin,
    ) -> WorkStack {
        let parents = HirType::Managed(ManagedType::Array(Box::new(HirType::Erased)));
        let positions = HirType::Managed(ManagedType::Array(Box::new(HirType::NUMBER)));
        params.push(json_param("parents", &parents, origin));
        params.push(json_param("positions", &positions, origin));
        WorkStack {
            parents: self.push(OpKind::Param(4), parents, origin.clone()),
            positions: self.push(OpKind::Param(5), positions, origin.clone()),
        }
    }

    pub(super) fn read_recursive(
        &mut self,
        mut context: Reading,
        at: ValueId,
        (root, have): (&Slot, &HirType),
        machine: &Machine,
        site: NodeId,
        origin: &Origin,
    ) -> ValueId {
        // The driver performs field stores, including the presence bits of
        // optional fields. It needs the layouts in its own builder.
        for opening in &machine.steps {
            if let HirType::Managed(ManagedType::Object(ty)) = opening.returns() {
                let _ = self.layout_of(site, ty);
            }
        }
        let zero = self.read_number(0.0, origin);
        let stack = WorkStack {
            parents: self.allocate_json_array(zero, HirType::Erased, origin),
            positions: self.allocate_json_array(zero, HirType::NUMBER, origin),
        };
        context.stack = Some(stack);
        let root = self.read_value(context, at, root, have, origin);
        let head = self.new_block();
        self.read_jump(head, Vec::new());
        self.switch_to(head);
        let count = self.push(
            OpKind::Length(stack.parents),
            HirType::NUMBER,
            origin.clone(),
        );
        let empty = self.read_is(count, 0.0, origin);
        let (done, dispatch) = (self.new_block(), self.new_block());
        self.read_branch(empty, done, dispatch);
        self.switch_to(dispatch);
        let (code, store) = self.pop_json_store(stack, origin);
        for opening in &machine.steps {
            self.dispatch_json_stores(context, (code, store), opening, head, origin);
        }
        self.terminate(Terminator::Unreachable);
        self.switch_to(done);
        root
    }

    pub(super) fn open_recursive(
        &mut self,
        context: Reading,
        at: ValueId,
        machine: &Machine,
        step: usize,
        site: NodeId,
        origin: &Origin,
    ) -> ValueId {
        let opening = &machine.steps[step];
        let stack = context.stack.expect("opening reader receives its stack");
        match &opening.shape {
            Shape::Object {
                ty,
                members,
                listed,
            } => {
                let _ = self.layout_of(site, *ty);
                let (object, found, zero) =
                    self.open_json_object(context, (at, *ty), members, *listed, origin);
                let parent = self.read_hold(object, &HirType::Erased, origin);
                for (index, (member, at)) in members.iter().zip(found).enumerate().rev() {
                    let code = opening.first_store + u32::try_from(index).expect("field index");
                    let store = Store {
                        parent,
                        at,
                        position: zero,
                    };
                    if member.required {
                        self.push_json_store(stack, code, store, origin);
                    } else {
                        self.schedule_json_store(stack, code, store, (at, zero, BinOp::Ge), origin);
                    }
                }
                object
            }
            Shape::Tuple { have, positions } => {
                if let HirType::Managed(ManagedType::Object(ty)) = have {
                    let _ = self.layout_of(site, *ty);
                }
                self.open_recursive_tuple(
                    context,
                    at,
                    opening.first_store,
                    positions.len(),
                    have,
                    origin,
                )
            }
            Shape::Array { have, .. } => {
                let kind = self.tape_entry(context.tape, at, 0.0, origin);
                self.read_only(context, (at, kind), Kind::Array, "an array", origin);
                let count = self.tape_entry(context.tape, at, 2.0, origin);
                let array = self.allocate_json_array(count, have.clone(), origin);
                let parent = self.read_hold(array, &HirType::Erased, origin);
                let at = self.read_add(at, ENTRY, origin);
                let zero = self.read_number(0.0, origin);
                let first = Store {
                    parent,
                    at,
                    position: zero,
                };
                self.schedule_json_store(
                    stack,
                    opening.first_store,
                    first,
                    (zero, count, BinOp::Lt),
                    origin,
                );
                array
            }
            Shape::Table { .. } => {
                let kind = self.tape_entry(context.tape, at, 0.0, origin);
                self.read_only(context, (at, kind), Kind::Object, "an object", origin);
                let end = self.tape_entry(context.tape, at, 1.0, origin);
                let table = self.new_json_table(opening.returns(), origin);
                let parent = self.read_hold(table, &HirType::Erased, origin);
                let at = self.read_add(at, ENTRY, origin);
                let first = Store {
                    parent,
                    at,
                    position: end,
                };
                self.schedule_json_store(
                    stack,
                    opening.first_store,
                    first,
                    (at, end, BinOp::Lt),
                    origin,
                );
                table
            }
            _ => unreachable!("only containers have opening steps"),
        }
    }

    fn open_recursive_tuple(
        &mut self,
        context: Reading,
        at: ValueId,
        first_store: u32,
        size: usize,
        have: &HirType,
        origin: &Origin,
    ) -> ValueId {
        let tuple = self.new_json_tuple(context, at, size, have, origin);
        let parent = self.read_hold(tuple, &HirType::Erased, origin);
        let zero = self.read_number(0.0, origin);
        let mut cursor = self.read_add(at, ENTRY, origin);
        let stack = context.stack.expect("opening reader receives its stack");
        let mut entries = Vec::with_capacity(size);
        for _ in 0..size {
            entries.push(cursor);
            cursor = self.tape_next(context.tape, cursor, origin);
        }
        for (index, at) in entries.into_iter().enumerate().rev() {
            let code = first_store + u32::try_from(index).expect("tuple index");
            self.push_json_store(
                stack,
                code,
                Store {
                    parent,
                    at,
                    position: zero,
                },
                origin,
            );
        }
        tuple
    }

    fn dispatch_json_stores(
        &mut self,
        context: Reading,
        (code, store): (ValueId, Store),
        opening: &Opening,
        head: BlockId,
        origin: &Origin,
    ) {
        let have = opening.returns();
        let first = opening.first_store;
        match &opening.shape {
            Shape::Object { members, .. } => {
                for (index, member) in (0_u32..).zip(members) {
                    let other = self.select_json_store(code, first + index, origin);
                    let parent =
                        self.push(OpKind::unerase(store.parent), have.clone(), origin.clone());
                    let value =
                        self.read_value(context, store.at, &member.slot, &member.ty, origin);
                    self.field_set(parent, member.field, value, origin);
                    self.read_jump(head, Vec::new());
                    self.switch_to(other);
                }
            }
            Shape::Tuple { positions, .. } => {
                let array = matches!(have, HirType::Managed(ManagedType::Array(_)));
                for (index, position) in (0_u32..).zip(positions) {
                    let other = self.select_json_store(code, first + index, origin);
                    let parent =
                        self.push(OpKind::unerase(store.parent), have.clone(), origin.clone());
                    let value =
                        self.read_value(context, store.at, &position.slot, &position.ty, origin);
                    self.store_tuple_position(parent, index, value, array, origin);
                    self.read_jump(head, Vec::new());
                    self.switch_to(other);
                }
            }
            Shape::Array {
                element,
                have: slot,
            } => {
                let other = self.select_json_store(code, first, origin);
                self.fill_json_element(context, store, first, element, (&have, slot), origin);
                self.read_jump(head, Vec::new());
                self.switch_to(other);
            }
            Shape::Table { element, .. } => {
                let other = self.select_json_store(code, first, origin);
                self.fill_json_entry(context, store, first, element, &have, origin);
                self.read_jump(head, Vec::new());
                self.switch_to(other);
            }
            _ => unreachable!("only containers have stores"),
        }
    }

    fn fill_json_element(
        &mut self,
        context: Reading,
        store: Store,
        code: u32,
        element: &Slot,
        (array_ty, slot): (&HirType, &HirType),
        origin: &Origin,
    ) {
        let stack = context.stack.expect("recursive driver owns the stack");
        let array = self.push(
            OpKind::unerase(store.parent),
            array_ty.clone(),
            origin.clone(),
        );
        let length = self.push(OpKind::Length(array), HirType::NUMBER, origin.clone());
        let index = self.read_add(store.position, 1.0, origin);
        let next = self.tape_next(context.tape, store.at, origin);
        let resume = Store {
            at: next,
            position: index,
            ..store
        };
        self.schedule_json_store(stack, code, resume, (index, length, BinOp::Lt), origin);
        let value = self.read_value(context, store.at, element, slot, origin);
        self.push(
            OpKind::ArraySet {
                array,
                index: store.position,
                value,
                checked: false,
            },
            HirType::Void,
            origin.clone(),
        );
    }

    fn fill_json_entry(
        &mut self,
        context: Reading,
        store: Store,
        code: u32,
        element: &Slot,
        have: &HirType,
        origin: &Origin,
    ) {
        let stack = context.stack.expect("recursive driver owns the stack");
        let table = self.push(OpKind::unerase(store.parent), have.clone(), origin.clone());
        let at = self.read_add(store.at, ENTRY, origin);
        let next = self.tape_next(context.tape, at, origin);
        let resume = Store { at: next, ..store };
        self.schedule_json_store(
            stack,
            code,
            resume,
            (next, store.position, BinOp::Lt),
            origin,
        );
        let value = self.read_value(context, at, element, &HirType::Erased, origin);
        self.insert_json_entry(context, store.at, table, have, value, origin);
    }

    fn select_json_store(&mut self, code: ValueId, wanted: u32, origin: &Origin) -> BlockId {
        let matches = self.read_is(code, f64::from(wanted), origin);
        let (found, other) = (self.new_block(), self.new_block());
        self.read_branch(matches, found, other);
        self.switch_to(found);
        other
    }

    fn schedule_json_store(
        &mut self,
        stack: WorkStack,
        code: u32,
        store: Store,
        (a, b, test): (ValueId, ValueId, BinOp),
        origin: &Origin,
    ) {
        let more = self.read_compare(test, a, b, origin);
        let (push, done) = (self.new_block(), self.new_block());
        self.read_branch(more, push, done);
        self.switch_to(push);
        self.push_json_store(stack, code, store, origin);
        self.read_jump(done, Vec::new());
        self.switch_to(done);
    }

    fn push_json_store(&mut self, stack: WorkStack, code: u32, store: Store, origin: &Origin) {
        self.runtime_call(
            "nts_array_push_value",
            vec![stack.parents, store.parent],
            HirType::NUMBER,
            origin.clone(),
        );
        let code = self.read_number(f64::from(code), origin);
        for value in [store.at, store.position, code] {
            self.runtime_call(
                "nts_array_push",
                vec![stack.positions, value],
                HirType::NUMBER,
                origin.clone(),
            );
        }
    }

    fn pop_json_store(&mut self, stack: WorkStack, origin: &Origin) -> (ValueId, Store) {
        let parent = self.runtime_call(
            "nts_array_pop_value",
            vec![stack.parents],
            HirType::Erased,
            origin.clone(),
        );
        let [code, position, at] = [(); 3].map(|()| {
            self.runtime_call(
                "nts_array_pop",
                vec![stack.positions],
                HirType::NUMBER,
                origin.clone(),
            )
        });
        (
            code,
            Store {
                parent,
                at,
                position,
            },
        )
    }
}
