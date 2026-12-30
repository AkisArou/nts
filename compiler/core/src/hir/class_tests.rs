//! A class test on an object that is there, asked of the object itself.
//!
//! # The cost it removes
//!
//! A pass that adds a class test has an object reference in hand and boxes it
//! to ask: [`OpKind::InstanceOf`] takes an erased value, and natively
//! `nts_is_class` then takes the box apart again -- a tag, a null test, the
//! object's descriptor, a compare. The reference's type already says it is no
//! number and no string. What it does not say is that it is not null.
//!
//! So where the object is known to be there, the test names the object and not
//! a box of it, and a backend answers with one load and one compare per class.
//! **The operand's type is the whole of that fact**: both native backends read
//! it, and nothing else tells them.
//!
//! Where null is not ruled out the box stays, and the helper with it. That is
//! the cheaper form there, not only the safe one: the helper is a call a C
//! compiler may hoist out of a loop whole, and a load behind a null test
//! written out is not.
//!
//! # What proves the object is there
//!
//! - **What already happened on every path here**: the object was made, or a
//!   field was read or written through it, or a method called on it, or a
//!   class test it passed. A fact is about one value of a name, so it ends
//!   where the value is computed again, which is what a loop does.
//! - **What a missing one would do next.** Null fails every class test, so it
//!   takes the false edge; where the first thing there that anyone could
//!   notice is a read through it, null ends the program at the test instead of
//!   a few instructions later. This is every test standing before an access: a
//!   guard (`interface_fields`), and the miss of a small dispatch
//!   (`small_dispatch`) whose default reads the face's field.
//!
//! **Asked of the finished program**, not marked by the pass that makes the
//! test. Such a default stops reading once the program is found to store
//! nothing in that field, and answers a constant; a mark made before that
//! would license a crash where null has an answer.
//!
//! # Where it runs
//!
//! Natively, after counting: the box is a second name for the reference, and
//! the passes that follow references read the program they always did. Before
//! the last collection, which takes the boxes nothing reads any more.

use std::collections::VecDeque;

use rustc_hash::{FxHashMap, FxHashSet};

use super::{
    Block, BlockId, Callee, Func, HirType, ManagedType, OpKind, Program, Terminator, ValueId,
};

/// Name the object itself in every class test whose object is there. Returns
/// how many tests that was.
pub(super) fn name_objects(program: &mut Program) -> usize {
    let readers: FxHashSet<String> = program
        .funcs
        .iter()
        .filter(|func| reads_its_receiver(func))
        .map(|func| func.name.clone())
        .collect();
    program
        .funcs
        .iter_mut()
        .map(|func| name_objects_in(func, &readers))
        .sum()
}

fn name_objects_in(func: &mut Func, readers: &FxHashSet<String>) -> usize {
    let tests: FxHashMap<ValueId, ValueId> = func
        .blocks
        .iter()
        .flat_map(|block| &block.ops)
        .filter_map(|&id| Some((id, boxed_object(func, id)?)))
        .collect();
    if tests.is_empty() {
        return 0;
    }
    let read_next: FxHashSet<ValueId> = func
        .blocks
        .iter()
        .filter_map(|block| null_is_read_next(func, block, &tests, readers))
        .collect();
    let present = Present::solve(func, &tests, &read_next);
    let mut named = Vec::new();
    for (at, entry) in present.entries.iter().enumerate() {
        let Some(entry) = entry else {
            continue;
        };
        let mut state = entry.clone();
        for &id in &func.blocks[at].ops {
            if let Some(&object) = tests.get(&id)
                && (read_next.contains(&id) || present.holds(func, &state, object))
            {
                named.push((id, object));
            }
            present.after(func, id, &mut state);
        }
    }
    for &(id, object) in &named {
        if let OpKind::InstanceOf { value, .. } = &mut func.values[id.0 as usize].kind {
            *value = object;
        }
    }
    named.len()
}

/// The class test that ends `block`, if a null object would be read through
/// before anything else a program or its reader could notice.
fn null_is_read_next(
    func: &Func,
    block: &Block,
    tests: &FxHashMap<ValueId, ValueId>,
    readers: &FxHashSet<String>,
) -> Option<ValueId> {
    let Terminator::Branch { cond, .. } = &block.terminator else {
        return None;
    };
    let object = root(func, *tests.get(cond)?);
    // Between the test and the branch, too.
    let tested = block.ops.iter().position(|op| op == cond)?;
    if !block.ops[tested + 1..]
        .iter()
        .all(|id| goes_unnoticed(&func.value(*id).kind))
    {
        return None;
    }
    let mut block = block;
    // Each step goes on to a block, and no path needs one twice.
    for _ in 0..func.blocks.len() {
        let next = match &block.terminator {
            Terminator::Jump { target, .. } => *target,
            // Null is an instance of nothing.
            Terminator::Branch {
                cond, else_target, ..
            } if matches!(func.value(*cond).kind, OpKind::InstanceOf { value, .. }
                if root(func, value) == object) =>
            {
                *else_target
            }
            _ => return None,
        };
        block = &func.blocks[next.0 as usize];
        if block.params.contains(&object) {
            return None;
        }
        match reads_first(func, block, object, readers) {
            First::Reads => return Some(*cond),
            First::Neither => {}
            First::SomethingElse => return None,
        }
    }
    None
}

/// What a block does first, of what matters where an object may be null.
enum First {
    /// Reads through the object, which ends the program if it is null.
    Reads,
    SomethingElse,
    /// Nothing anyone could notice: its terminator decides.
    Neither,
}

fn reads_first(func: &Func, block: &Block, object: ValueId, readers: &FxHashSet<String>) -> First {
    for &id in &block.ops {
        let kind = &func.value(id).kind;
        let read = match kind {
            OpKind::Call {
                callee: Callee::Direct(name),
                args,
                ..
            } if readers.contains(name) => args.first().copied(),
            _ => read_through(kind),
        };
        if read.is_some_and(|read| root(func, read) == object) {
            return First::Reads;
        }
        // The object made again is another one.
        if id == object || !goes_unnoticed(kind) {
            return First::SomethingElse;
        }
    }
    First::Neither
}

/// Whether calling `func` reads through its first argument before anything
/// else could be noticed.
fn reads_its_receiver(func: &Func) -> bool {
    let Some(entry) = func.blocks.first() else {
        return false;
    };
    entry
        .ops
        .iter()
        .find(|id| matches!(func.value(**id).kind, OpKind::Param(0)))
        .is_some_and(|&receiver| {
            let rest = entry.ops.iter().filter(|id| **id != receiver);
            rest.map(|id| &func.value(*id).kind)
                .find(|kind| !goes_unnoticed(kind))
                .and_then(read_through)
                .is_some_and(|read| root(func, read) == receiver)
        })
}

/// Whether nobody can tell that an operation ran: it stops nothing, writes
/// nothing and allocates nothing.
fn goes_unnoticed(kind: &OpKind) -> bool {
    matches!(
        kind,
        OpKind::Param(_)
            | OpKind::ConstInt(_)
            | OpKind::ConstFloat(_)
            | OpKind::ConstBool(_)
            | OpKind::ConstNull
            | OpKind::ConstUndefined
            | OpKind::Convert(_)
            | OpKind::FieldView { .. }
            | OpKind::TagOf { .. }
            | OpKind::InstanceOf { .. }
            | OpKind::Erase { .. }
            | OpKind::Unerase { failure: None, .. }
    )
}

/// The object a class test asks about, whether it names the object or a box
/// made of it.
pub(super) fn tested_object(func: &Func, value: ValueId) -> Option<ValueId> {
    let object = match func.value(value).kind {
        OpKind::Erase { value, .. } => value,
        _ => value,
    };
    is_object(&func.value(object).ty).then_some(object)
}

fn is_object(ty: &HirType) -> bool {
    matches!(ty, HirType::Managed(ManagedType::Object(_)))
}

/// The object `id` tests through a box of it.
fn boxed_object(func: &Func, id: ValueId) -> Option<ValueId> {
    let OpKind::InstanceOf { value, .. } = func.value(id).kind else {
        return None;
    };
    (func.value(value).ty == HirType::Erased)
        .then(|| tested_object(func, value))
        .flatten()
}

fn read_through(kind: &OpKind) -> Option<ValueId> {
    match kind {
        OpKind::FieldGet { object, .. } | OpKind::FieldSet { object, .. } => Some(*object),
        OpKind::Call {
            callee: Callee::Virtual { .. } | Callee::Closure { .. },
            args,
            ..
        } => args.first().copied(),
        _ => None,
    }
}

/// The value a name of an object was first given: a box, what is read back out
/// of one, and a view through another type are the same reference.
fn root(func: &Func, mut value: ValueId) -> ValueId {
    loop {
        value = match func.value(value).kind {
            OpKind::Erase { value, .. }
            | OpKind::Unerase { value, .. }
            | OpKind::FieldView { value, .. } => value,
            OpKind::Convert(source)
                if is_object(&func.value(value).ty) && is_object(&func.value(source).ty) =>
            {
                source
            }
            _ => return value,
        };
    }
}

/// Which of the tested objects are there, by [`Present::slots`]'s numbers.
type State = Vec<bool>;

/// The tested objects that are there on every path to each block.
struct Present<'t> {
    /// The tests that a null object would not get past.
    read_next: &'t FxHashSet<ValueId>,
    /// A number for each value a tested object is a name of.
    slots: FxHashMap<ValueId, usize>,
    /// At each block's entry, or none where nothing reaches it.
    entries: Vec<Option<State>>,
}

impl<'t> Present<'t> {
    fn solve(
        func: &Func,
        tests: &FxHashMap<ValueId, ValueId>,
        read_next: &'t FxHashSet<ValueId>,
    ) -> Self {
        let mut slots = FxHashMap::default();
        for &object in tests.values() {
            let next = slots.len();
            slots.entry(root(func, object)).or_insert(next);
        }
        let mut solved = Self {
            entries: vec![None; func.blocks.len()],
            slots,
            read_next,
        };
        let mut waiting = VecDeque::new();
        let start = vec![false; solved.slots.len()];
        solved.arrive(func, BlockId(0), &start, &mut waiting);
        while let Some(at) = waiting.pop_front() {
            solved.flow(func, at, &mut waiting);
        }
        solved
    }

    /// Carry one block's entry through it to each block it can go to.
    fn flow(&mut self, func: &Func, at: BlockId, waiting: &mut VecDeque<BlockId>) {
        let Some(mut state) = self.entries[at.0 as usize].clone() else {
            return;
        };
        let block = &func.blocks[at.0 as usize];
        for &id in &block.ops {
            // A rejected `await` leaves from here, before what follows it.
            if let OpKind::Await {
                rejects_to: Some(rejection),
                ..
            } = &func.value(id).kind
            {
                self.arrive(func, rejection.handler, &state, waiting);
            }
            self.after(func, id, &mut state);
        }
        if let Terminator::Branch {
            cond,
            then_target,
            else_target,
            ..
        } = &block.terminator
            && then_target != else_target
            && let OpKind::InstanceOf { value, .. } = func.value(*cond).kind
        {
            let mut passed = state.clone();
            self.found(func, value, &mut passed);
            self.arrive(func, *then_target, &passed, waiting);
            self.arrive(func, *else_target, &state, waiting);
            return;
        }
        for target in block.terminator.successors() {
            self.arrive(func, target, &state, waiting);
        }
    }

    /// Keep at `target` only what also holds on this way in. The block's own
    /// parameters are new values, about which nothing is known yet.
    fn arrive(
        &mut self,
        func: &Func,
        target: BlockId,
        state: &State,
        waiting: &mut VecDeque<BlockId>,
    ) {
        let mut state = state.clone();
        for param in &func.blocks[target.0 as usize].params {
            self.forget(*param, &mut state);
        }
        let entry = &mut self.entries[target.0 as usize];
        let merged = match entry {
            Some(known) => known.iter().zip(&state).map(|(a, b)| *a && *b).collect(),
            None => state,
        };
        if entry.as_ref() != Some(&merged) {
            *entry = Some(merged);
            waiting.push_back(target);
        }
    }

    /// What is known once `id` has run.
    fn after(&self, func: &Func, id: ValueId, state: &mut State) {
        let kind = &func.value(id).kind;
        if let Some(object) = read_through(kind) {
            self.found(func, object, state);
        }
        if let OpKind::InstanceOf { value, .. } = kind
            && self.read_next.contains(&id)
        {
            self.found(func, *value, state);
        }
        self.forget(id, state);
        if matches!(kind, OpKind::ObjectNew { .. } | OpKind::ClosureStatic) {
            self.found(func, id, state);
        }
    }

    fn holds(&self, func: &Func, state: &State, object: ValueId) -> bool {
        self.slots
            .get(&root(func, object))
            .is_some_and(|slot| state[*slot])
    }

    fn found(&self, func: &Func, object: ValueId, state: &mut State) {
        if let Some(slot) = self.slots.get(&root(func, object)) {
            state[*slot] = true;
        }
    }

    fn forget(&self, value: ValueId, state: &mut State) {
        if let Some(slot) = self.slots.get(&value) {
            state[*slot] = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hir::{Absent, ClassTest, Op, Rejection, TypeId};
    use nts_diagnostics::{Location, SourceId, Span};
    use nts_semantic_schema::Origin;

    /// A function under construction, whose parameter 0 is an object.
    struct Body(Func);

    fn origin() -> Origin {
        Origin::source(Location {
            file: SourceId(0),
            span: Span::new(0, 1),
        })
    }

    fn object() -> HirType {
        HirType::Managed(ManagedType::Object(TypeId(1)))
    }

    fn jump(target: u32) -> Terminator {
        Terminator::Jump {
            target: BlockId(target),
            args: Vec::new(),
        }
    }

    impl Body {
        fn new(terminators: Vec<Terminator>) -> Self {
            Self(Func {
                name: "class-tests".to_owned(),
                params: Vec::new(),
                return_type: HirType::Void,
                written_return: None,
                written_return_elements: Vec::new(),
                validation: None,
                result_absent: Absent::Impossible,
                values: Vec::new(),
                blocks: terminators
                    .into_iter()
                    .map(|terminator| Block {
                        params: Vec::new(),
                        ops: Vec::new(),
                        terminator,
                    })
                    .collect(),
                origin: origin(),
                exported: false,
                raises: false,
                initializes_receiver: false,
                frame: None,
                abstract_declaration: false,
                async_result: None,
                obligations: Vec::new(),
                exact: FxHashMap::default(),
            })
        }

        fn value(&mut self, kind: OpKind, ty: HirType) -> ValueId {
            let id = ValueId(u32::try_from(self.0.values.len()).unwrap_or(u32::MAX));
            self.0.values.push(Op {
                kind,
                ty,
                origin: origin(),
            });
            id
        }

        fn push(&mut self, at: usize, kind: OpKind, ty: HirType) -> ValueId {
            let id = self.value(kind, ty);
            self.0.blocks[at].ops.push(id);
            id
        }

        fn read(&mut self, at: usize, object: ValueId) -> ValueId {
            self.push(at, OpKind::FieldGet { object, field: 0 }, HirType::NUMBER)
        }

        /// A class test of a box of `object`.
        fn test(&mut self, at: usize, object: ValueId) -> ValueId {
            let boxed = OpKind::Erase {
                value: object,
                absent: Absent::Impossible,
                slots: Absent::Impossible,
            };
            let value = self.push(at, boxed, HirType::Erased);
            let classes = vec![TypeId(1)];
            let asked = OpKind::InstanceOf {
                value,
                classes,
                test: ClassTest::Class,
            };
            self.push(at, asked, HirType::Bool)
        }

        fn branch(&mut self, at: usize, cond: ValueId, yes: u32, no: u32) {
            self.0.blocks[at].terminator = Terminator::Branch {
                cond,
                then_target: BlockId(yes),
                then_args: Vec::new(),
                else_target: BlockId(no),
                else_args: Vec::new(),
            };
        }

        fn name(&mut self) -> usize {
            name_objects_in(&mut self.0, &FxHashSet::default())
        }

        fn names_object(&self, test: ValueId) -> bool {
            matches!(self.0.value(test).kind, OpKind::InstanceOf { value, .. }
                if self.0.value(value).ty == object())
        }
    }

    #[test]
    fn a_test_names_its_object_only_past_a_read_through_it() {
        let mut body = Body::new(vec![Terminator::Return(None)]);
        let p = body.push(0, OpKind::Param(0), object());
        let before = body.test(0, p);
        body.read(0, p);
        let after = body.test(0, p);
        assert_eq!(body.name(), 1);
        assert!(!body.names_object(before) && body.names_object(after));
    }

    /// A test whose false edge goes through a second test to block 3, which
    /// does `first` and then reads through the object.
    fn missed(first: Option<OpKind>) -> bool {
        let returns = || Terminator::Return(None);
        let mut body = Body::new(vec![returns(), returns(), returns(), returns()]);
        let p = body.push(0, OpKind::Param(0), object());
        let one = body.test(0, p);
        body.branch(0, one, 1, 2);
        let two = body.test(2, p);
        body.branch(2, two, 1, 3);
        if let Some(first) = first {
            body.push(3, first, HirType::NUMBER);
        }
        body.read(3, p);
        body.name();
        assert_eq!(body.names_object(one), body.names_object(two));
        body.names_object(one)
    }

    #[test]
    fn a_test_whose_miss_reads_first_names_its_object() {
        assert!(missed(None));
        assert!(missed(Some(OpKind::ConstFloat(1.0))));
        let write = OpKind::GlobalSet {
            global: 0,
            value: ValueId(0),
        };
        assert!(!missed(Some(write)), "null is seen to get that far");
    }

    /// A miss that calls a function: whether it reads its receiver decides.
    #[test]
    fn a_called_default_licenses_a_test_only_if_it_reads() {
        for reads in [true, false] {
            let returns = || Terminator::Return(None);
            let mut body = Body::new(vec![returns(), returns(), returns()]);
            let p = body.push(0, OpKind::Param(0), object());
            let test = body.test(0, p);
            body.branch(0, test, 1, 2);
            let call = OpKind::Call {
                callee: Callee::Direct("default".to_owned()),
                args: vec![p],
                frame: None,
            };
            body.push(2, call, HirType::NUMBER);
            let mut default = Body::new(vec![returns()]);
            let receiver = default.push(0, OpKind::Param(0), object());
            assert!(!reads_its_receiver(&default.0));
            if reads {
                default.read(0, receiver);
            }
            let readers = reads_its_receiver(&default.0)
                .then(|| "default".to_owned())
                .into_iter()
                .collect();
            assert_eq!(name_objects_in(&mut body.0, &readers), usize::from(reads));
            assert_eq!(body.names_object(test), reads);
        }
    }

    /// Blocks 1 and 2 meet in 3; `both` says whether 2 reads through it too.
    fn joined(both: bool) -> bool {
        let mut body = Body::new(vec![jump(1), jump(3), jump(3), Terminator::Return(None)]);
        let p = body.push(0, OpKind::Param(0), object());
        let cond = body.push(0, OpKind::ConstBool(true), HirType::Bool);
        body.branch(0, cond, 1, 2);
        body.read(1, p);
        if both {
            body.read(2, p);
        }
        let test = body.test(3, p);
        body.name();
        body.names_object(test)
    }

    #[test]
    fn a_join_keeps_only_what_every_way_in_proved() {
        assert!(joined(true));
        assert!(!joined(false));
    }

    #[test]
    fn a_passed_test_proves_the_object_on_its_own_edge_only() {
        let returns = || Terminator::Return(None);
        let mut body = Body::new(vec![returns(), returns(), returns()]);
        let p = body.push(0, OpKind::Param(0), object());
        let cond = body.test(0, p);
        body.branch(0, cond, 1, 2);
        let passed = body.test(1, p);
        let failed = body.test(2, p);
        assert_eq!(body.name(), 1);
        assert!(body.names_object(passed) && !body.names_object(failed));
    }

    /// A loop whose body tests its variable and then reads through it. The next
    /// round's is another value, whether the header's parameter carries it or
    /// the body makes it. The function's own parameter is one value for good.
    #[test]
    fn a_loop_forgets_what_it_knew_of_the_last_value() {
        let mut body = Body::new(vec![jump(1), jump(1)]);
        let given = body.push(0, OpKind::Param(0), object());
        body.read(0, given);
        let round = body.value(OpKind::BlockParam(0), object());
        body.0.blocks[1].params.push(round);
        let of_round = body.test(1, round);
        let of_given = body.test(1, given);
        body.read(1, round);
        let made = body.push(1, OpKind::GlobalGet(0), object());
        let of_made = body.test(1, made);
        body.read(1, made);
        for at in 0..2 {
            let value = if at == 0 { given } else { made };
            body.0.blocks[at].terminator = Terminator::Jump {
                target: BlockId(1),
                args: vec![value],
            };
        }
        assert_eq!(body.name(), 1);
        assert!(
            !body.names_object(of_round),
            "the header's parameter is new"
        );
        assert!(
            !body.names_object(of_made),
            "a value is new where it is made"
        );
        assert!(body.names_object(of_given), "nothing writes the parameter");
    }

    /// The handler of a rejected `await` is reached from before what follows
    /// the `await`, so a read after it says nothing there.
    fn handler_after(read_first: bool) -> bool {
        let returns = || Terminator::Return(None);
        let mut body = Body::new(vec![returns(), returns()]);
        let p = body.push(0, OpKind::Param(0), object());
        if read_first {
            body.read(0, p);
        }
        let rejects_to = Some(Rejection {
            handler: BlockId(1),
            args: Vec::new(),
            reason_at: 0,
        });
        let promise = body.push(0, OpKind::ConstNull, object());
        let awaited = OpKind::Await {
            promise,
            rejects_to,
        };
        body.push(0, awaited, HirType::Void);
        body.read(0, p);
        let test = body.test(1, p);
        body.name();
        body.names_object(test)
    }

    #[test]
    fn a_handler_knows_only_what_came_before_the_await() {
        assert!(handler_after(true));
        assert!(!handler_after(false));
    }
}
