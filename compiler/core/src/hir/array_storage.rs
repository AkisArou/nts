//! Where a loop indexes an array through one load of its element storage.
//!
//! An array keeps its elements in a block it points at (`NtsArray::elements`
//! in `nts_runtime.h`), and every element read or write loads that pointer
//! first. A backend's compiler cannot keep the pointer in a register across a
//! loop by itself. An object field is stored through a `may_alias` struct in
//! C, so any field store in the loop may have moved it. And where nothing
//! stores, the load usually sits after the loop's `i < xs.length` test, where
//! clang and LLVM may not move it above the test without knowing the array is
//! there. So `awfy-nbody` loaded `bodies`' storage once per outer iteration
//! and once per `forEach`, six loads a step that no source line asks for. This
//! module is the one decision both native backends read: which element
//! accesses in a loop index one load of the storage made before the loop.
//!
//! # Where a view is made
//!
//! At the end of the block entering a loop
//! ([`super::loops::NaturalLoop::entry`]), outermost loop first, so a view
//! made for an outer loop serves the loops inside it. A view has a root, which
//! is the array whose storage it loads:
//!
//! - an array value defined outside the loop ([`Root::Value`]), as the array
//!   a `forEach` walks;
//! - or a read of a field or module binding inside the loop ([`Root::Read`]),
//!   as `this.bodies` in `for (let i = 0; i < this.bodies.length; i++)`.
//!   Nothing in the loop may store that slot, so every read of it in the loop
//!   loads the same array, and the backend loads the slot once more at the
//!   entry to reach it.
//!
//! It serves every element read and write in the loop whose array is the
//! value, or a read of the slot. Only the storage pointer moves: the
//! program's own reads of the array, and of its length, stay where they are.
//! Measured on `awfy-nbody` C, the storage alone removed the six loads
//! (136,250,921 to 134,750,942 instructions), while also holding the array and
//! its length in locals made clang reshape the outer loop and cost 4.6%.
//!
//! # Why the storage stays the same
//!
//! The storage pointer changes only when the array grows or shrinks
//! (`nts_array_reserve`) or dies. Nothing in the loop may store the extent of
//! any array ([`super::slot_effects::Key::Extent`]): no append, no
//! length-changing helper, no callee whose closure does either, and no code
//! this cannot see. The array outlives the loop's last access to it: a value
//! root is used in the loop, and a slot root's slot keeps the array it holds.
//! A release in the loop is code that may run (`Effect::Runs`), so a loop
//! that releases has no view. A function that suspends has none either: a
//! view would have to survive the suspension in the function's frame.
//!
//! # Why the load may run before the loop
//!
//! It runs even when the loop runs no iteration, which the program did not do,
//! so it is made only where the program reads the same array anyway:
//!
//! - a read of the value's length or an element dominates the entry's end, or
//!   the value was allocated where it is defined;
//! - or the entry's one successor is the loop's header, and the header reads
//!   the array's length (or an element) before any operation that may raise,
//!   store or run code. Every way into the loop then reaches that read with
//!   nothing observable between it and the entry's end.
//!
//! # Only where it pays
//!
//! A view is made only in a loop that may write memory
//! ([`super::string_units::stores`]): a loop that writes nothing lets clang
//! and LLVM keep the pointer themselves, and a view there adds only a
//! register held across the loop, which `string_units` measured as a loss.

use std::cell::OnceCell;

use rustc_hash::{FxHashMap, FxHashSet};

use super::loops::NaturalLoop;
use super::slot_effects::{Key, SlotEffects};
use super::{ArrayFill, BlockId, Func, HirType, ManagedType, OpKind, Program, Terminator, ValueId};

/// Payload layouts named by the reachable allocations in an emitted product.
#[must_use]
pub fn record_layouts(program: &Program) -> std::collections::BTreeSet<usize> {
    program
        .native_funcs()
        .flat_map(|func| {
            func.blocks.iter().flat_map(|block| {
                block
                    .ops
                    .iter()
                    .filter_map(|&id| match func.value(id).kind {
                        OpKind::ArrayNew {
                            fill: ArrayFill::Record(layout),
                            ..
                        } => Some(layout),
                        _ => None,
                    })
            })
        })
        .collect()
}

/// Name shared by the allocation and the emitted payload type.
#[must_use]
pub fn record_name(layout: usize) -> String {
    format!("__nts_array_record_{layout}")
}

/// The array a view loads the storage of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Root {
    /// An array value defined before the loop.
    Value(ValueId),
    /// A `FieldGet` or `GlobalGet` in the loop's header, read once more at the
    /// entry's end: nothing in the loop stores its slot.
    Read(ValueId),
}

/// One load of an array's element storage, at the end of the block entering a
/// loop, shared by the loop's element accesses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    pub root: Root,
    /// The array's type, which says its elements' type.
    pub ty: HirType,
    /// The block at whose end, before its terminator, the storage is loaded.
    pub at: BlockId,
}

/// The views of one function.
#[derive(Debug, Clone, Default)]
pub struct FuncViews {
    pub views: Vec<View>,
    /// Each element read or write served by a view, and its view's index.
    accesses: FxHashMap<ValueId, usize>,
    ends: FxHashMap<BlockId, Vec<usize>>,
}

impl FuncViews {
    /// The view serving the element access `op`, by index, if one does.
    #[must_use]
    pub fn access(&self, op: ValueId) -> Option<(usize, &View)> {
        let at = *self.accesses.get(&op)?;
        Some((at, &self.views[at]))
    }

    /// The views made at the end of `block`.
    #[must_use]
    pub fn at_end(&self, block: BlockId) -> &[usize] {
        self.ends.get(&block).map_or(&[], Vec::as_slice)
    }

    fn add(&mut self, view: View, accesses: impl IntoIterator<Item = ValueId>) {
        let at = self.views.len();
        self.ends.entry(view.at).or_default().push(at);
        self.views.push(view);
        for access in accesses {
            self.accesses.insert(access, at);
        }
    }
}

/// Every function's views.
#[derive(Debug, Clone, Default)]
pub struct Views(FxHashMap<String, FuncViews>);

impl Views {
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The views of `func`, if it has any.
    #[must_use]
    pub fn of(&self, func: &Func) -> Option<&FuncViews> {
        self.0.get(&func.name)
    }

    /// The view serving the element access `op` of `func`, if one does.
    #[must_use]
    pub fn access(&self, func: &Func, op: ValueId) -> Option<(usize, &View)> {
        self.of(func)?.access(op)
    }
}

/// Plan the views of a prepared program.
///
/// What may store a slot or an array's extent is a question about the whole
/// program, asked only once a loop has an array to view: a program with none
/// does not pay for the answer.
#[must_use]
pub fn plan(program: &Program) -> Views {
    let planner = Planner::new(program);
    Views(
        program
            .funcs
            .iter()
            .filter_map(|func| {
                let views = planner.plan(func);
                (!views.views.is_empty()).then(|| (func.name.clone(), views))
            })
            .collect(),
    )
}

/// Plans one body at a time against one program's slot effects.
///
/// A backend that edits a body after preparation (the C emitter removes
/// stores nothing reads, and the code only they used, once its refusals
/// settle) plans the edited body again here, since the plan's value ids and
/// roots are the original body's. Removing operations only removes loads and
/// stores, so the whole program's effects still bound what the edited
/// program's do.
pub struct Planner<'p> {
    program: &'p Program,
    effects: OnceCell<SlotEffects>,
}

impl<'p> Planner<'p> {
    #[must_use]
    pub fn new(program: &'p Program) -> Self {
        Self {
            program,
            effects: OnceCell::new(),
        }
    }

    /// The views of `func`, a body of this program or an edit of one.
    #[must_use]
    pub fn plan(&self, func: &Func) -> FuncViews {
        plan_func(func, &|| {
            self.effects.get_or_init(|| SlotEffects::of(self.program))
        })
    }
}

impl std::fmt::Debug for Planner<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Planner")
            .field("planned", &self.effects.get().is_some())
            .finish_non_exhaustive()
    }
}

/// A slot read: a field of one object, or a module binding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Slot {
    Field(ValueId, u32),
    Global(u32),
}

fn slot_of(func: &Func, value: ValueId) -> Option<Slot> {
    match func.values[value.0 as usize].kind {
        OpKind::FieldGet { object, field } => Some(Slot::Field(object, field)),
        OpKind::GlobalGet(global) => Some(Slot::Global(global)),
        _ => None,
    }
}

/// Whether `value` is an array whose elements sit in its own storage block.
fn indexed_array(func: &Func, value: ValueId) -> bool {
    matches!(
        func.values[value.0 as usize].ty,
        HirType::Managed(ManagedType::Array(_))
    )
}

/// The array an element access indexes.
fn accessed(func: &Func, op: ValueId) -> Option<ValueId> {
    match func.values[op.0 as usize].kind {
        OpKind::ArrayGet { array, .. } | OpKind::ArraySet { array, .. }
            if indexed_array(func, array) =>
        {
            Some(array)
        }
        _ => None,
    }
}

/// The array `op` dereferences: a length read or an element access.
fn dereferenced(func: &Func, op: ValueId) -> Option<ValueId> {
    match func.values[op.0 as usize].kind {
        OpKind::Length(array) if indexed_array(func, array) => Some(array),
        _ => accessed(func, op),
    }
}

/// Whether `op` cannot raise, store or run code, so that nothing between the
/// end of a loop's entry and the header's read after it can be observed: a
/// load, a constant, or arithmetic on scalars.
fn quiet(func: &Func, op: ValueId) -> bool {
    match &func.values[op.0 as usize].kind {
        OpKind::Param(_)
        | OpKind::BlockParam(_)
        | OpKind::ConstInt(_)
        | OpKind::ConstFloat(_)
        | OpKind::ConstBool(_)
        | OpKind::FieldGet { .. }
        | OpKind::GlobalGet(_)
        | OpKind::Length(_)
        | OpKind::ArrayGet { checked: false, .. } => true,
        OpKind::Binary { .. } | OpKind::Unary { .. } | OpKind::Convert(_) => {
            !super::string_units::stores(func, op)
        }
        _ => false,
    }
}

/// What a view's root is: the value itself, or the slot every read of which
/// in the loop loads the same array.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Origin {
    Value(ValueId),
    Slot(Slot),
}

fn plan_func<'p>(func: &Func, effects: &impl Fn() -> &'p SlotEffects) -> FuncViews {
    let mut views = FuncViews::default();
    let placed = || func.blocks.iter().flat_map(|block| &block.ops).copied();
    let suspends = placed().any(|op| {
        matches!(
            func.values[op.0 as usize].kind,
            OpKind::Await { .. } | OpKind::Yield { .. } | OpKind::Suspend { .. }
        )
    });
    if suspends || !placed().any(|op| accessed(func, op).is_some()) {
        return views;
    }
    let body = Body::of(func);
    let mut served: FxHashSet<ValueId> = FxHashSet::default();
    for found in super::loops::natural_loops(func) {
        if !body.reachable.contains(&found.header) {
            continue;
        }
        let ops = || {
            found
                .members
                .iter()
                .flat_map(|block| &func.blocks[block.0 as usize].ops)
                .copied()
        };
        let mut accesses = body.accesses(&found, &served);
        if accesses.is_empty() || !ops().any(|op| super::string_units::stores(func, op)) {
            continue;
        }
        let effects = effects();
        let stores = |key: Key| {
            ops().any(|op| {
                let access = effects.access(func, op);
                effects.reaches(&access.stores, key)
            })
        };
        if stores(Key::Extent) {
            continue;
        }
        let mut origins: Vec<Origin> = accesses.keys().copied().collect();
        origins.sort_unstable_by_key(|origin| match origin {
            Origin::Value(value) => (0, value.0, 0),
            Origin::Slot(Slot::Field(object, field)) => (1, object.0, *field),
            Origin::Slot(Slot::Global(global)) => (2, *global, 0),
        });
        for origin in origins {
            let root = match origin {
                Origin::Value(array) => {
                    if !body.proved_before(&found, array) {
                        continue;
                    }
                    Root::Value(array)
                }
                Origin::Slot(slot) => {
                    let key = match slot {
                        Slot::Field(object, field) => effects.field(func, object, field),
                        Slot::Global(global) => Key::Global(global),
                    };
                    if stores(key) {
                        continue;
                    }
                    let Some(read) =
                        header_reads(func, &found, |value| slot_of(func, value) == Some(slot))
                    else {
                        continue;
                    };
                    Root::Read(read)
                }
            };
            let served_here = accesses.remove(&origin).unwrap_or_default();
            served.extend(served_here.iter().copied());
            let array = match root {
                Root::Value(array) | Root::Read(array) => array,
            };
            views.add(
                View {
                    root,
                    ty: func.values[array.0 as usize].ty.clone(),
                    at: found.entry,
                },
                served_here,
            );
        }
    }
    views
}

/// What one function's plan asks of its blocks: which are reachable, which
/// dominates which, where each value is defined and where each array is
/// dereferenced.
struct Body<'f> {
    func: &'f Func,
    reachable: FxHashSet<BlockId>,
    idom: Vec<Option<BlockId>>,
    defined: FxHashMap<ValueId, BlockId>,
    dereferences: FxHashMap<ValueId, Vec<BlockId>>,
}

impl<'f> Body<'f> {
    fn of(func: &'f Func) -> Self {
        let reachable = super::verify::reachable_blocks(func);
        let idom = super::verify::dominators(func, &reachable);
        let mut defined: FxHashMap<ValueId, BlockId> = FxHashMap::default();
        for (index, block) in func.blocks.iter().enumerate() {
            let id = BlockId(u32::try_from(index).unwrap_or(u32::MAX));
            for &value in block.params.iter().chain(&block.ops) {
                defined.insert(value, id);
            }
        }
        // Where each array value is dereferenced, for the proof that a value
        // root is an array before the loop.
        let mut dereferences: FxHashMap<ValueId, Vec<BlockId>> = FxHashMap::default();
        for &block in &reachable {
            for &op in &func.blocks[block.0 as usize].ops {
                if let Some(array) = dereferenced(func, op) {
                    dereferences.entry(array).or_default().push(block);
                }
            }
        }
        Self {
            func,
            reachable,
            idom,
            defined,
            dereferences,
        }
    }

    fn dominates(&self, over: BlockId, under: BlockId) -> bool {
        let mut at = Some(under);
        while let Some(block) = at {
            if block == over {
                return true;
            }
            at = self.idom[block.0 as usize];
        }
        false
    }

    /// Whether `value` is defined outside the loop, before its entry.
    fn outside(&self, found: &NaturalLoop, value: ValueId) -> bool {
        self.defined.get(&value).is_some_and(|block| {
            !found.members.contains(block) && self.dominates(*block, found.entry)
        })
    }

    /// Each root's element accesses in the loop not already `served` by an
    /// enclosing loop's view, in value order so the plan does not depend on
    /// hashing.
    fn accesses(
        &self,
        found: &NaturalLoop,
        served: &FxHashSet<ValueId>,
    ) -> FxHashMap<Origin, Vec<ValueId>> {
        let func = self.func;
        let mut accesses: FxHashMap<Origin, Vec<ValueId>> = FxHashMap::default();
        for &block in &found.members {
            for &op in &func.blocks[block.0 as usize].ops {
                let Some(array) = accessed(func, op) else {
                    continue;
                };
                if served.contains(&op) {
                    continue;
                }
                let origin = if self.outside(found, array) {
                    Origin::Value(array)
                } else {
                    match slot_of(func, array) {
                        Some(Slot::Field(object, field)) if self.outside(found, object) => {
                            Origin::Slot(Slot::Field(object, field))
                        }
                        Some(Slot::Global(global)) => Origin::Slot(Slot::Global(global)),
                        _ => continue,
                    }
                };
                accesses.entry(origin).or_default().push(op);
            }
        }
        accesses
    }

    /// Whether the program reads `array` as an array on every way into the
    /// loop: it was allocated where it is defined, a read of it dominates the
    /// entry, or the header reads it first.
    fn proved_before(&self, found: &NaturalLoop, array: ValueId) -> bool {
        let func = self.func;
        matches!(func.values[array.0 as usize].kind, OpKind::ArrayNew { .. })
            || self.dereferences.get(&array).is_some_and(|blocks| {
                blocks
                    .iter()
                    .any(|&block| self.dominates(block, found.entry))
            })
            || header_reads(func, found, |value| value == array).is_some()
    }
}

/// The array value the loop's header dereferences before anything that may
/// raise, store or run code, among those `matches` accepts -- when the
/// entry's one successor is the header, so every way into the loop reaches
/// that read with nothing observable after the entry's end.
fn header_reads(
    func: &Func,
    found: &NaturalLoop,
    matches: impl Fn(ValueId) -> bool,
) -> Option<ValueId> {
    let enters = matches!(
        &func.blocks[found.entry.0 as usize].terminator,
        Terminator::Jump { target, .. } if *target == found.header
    );
    if !enters {
        return None;
    }
    for &op in &func.blocks[found.header.0 as usize].ops {
        if let Some(array) = dereferenced(func, op)
            && matches(array)
        {
            return Some(array);
        }
        if !quiet(func, op) {
            return None;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use nts_diagnostics::{Location, SourceId, Span};
    use nts_semantic_schema::Origin;

    use super::super::{
        Absent, ArrayFill, BinOp, Block, Callee, Op, Param, ParamShape, facts::Facts,
    };
    use super::*;

    fn origin() -> Origin {
        Origin::source(Location {
            file: SourceId(0),
            span: Span::new(0, 1),
        })
    }

    fn array() -> HirType {
        HirType::Managed(ManagedType::Array(Box::new(HirType::NUMBER)))
    }

    /// A function built a block at a time, each operation placed at the end
    /// of the block named.
    struct Build {
        params: Vec<Param>,
        values: Vec<Op>,
        blocks: Vec<Block>,
    }

    impl Build {
        /// `blocks` blocks, each returning until it is given a terminator.
        fn new(blocks: usize) -> Self {
            Self {
                params: Vec::new(),
                values: Vec::new(),
                blocks: (0..blocks)
                    .map(|_| Block {
                        params: Vec::new(),
                        ops: Vec::new(),
                        terminator: Terminator::Return(None),
                    })
                    .collect(),
            }
        }

        fn place(&mut self, at: u32, kind: OpKind, ty: HirType) -> ValueId {
            let id = ValueId(u32::try_from(self.values.len()).unwrap_or(u32::MAX));
            self.values.push(Op {
                kind,
                ty,
                origin: origin(),
            });
            self.blocks[at as usize].ops.push(id);
            id
        }

        /// The next parameter, read in the entry block.
        fn param(&mut self, ty: HirType) -> ValueId {
            let index = u32::try_from(self.params.len()).unwrap_or(u32::MAX);
            self.params.push(Param {
                name: format!("p{index}"),
                ty: ty.clone(),
                origin: origin(),
                known: Facts::TOP,
                written: None,
                shape: ParamShape::Ordinary,
            });
            self.place(0, OpKind::Param(index), ty)
        }

        fn zero(&mut self, at: u32) -> ValueId {
            self.place(at, OpKind::ConstFloat(0.0), HirType::NUMBER)
        }

        fn length(&mut self, at: u32, array: ValueId) -> ValueId {
            self.place(at, OpKind::Length(array), HirType::NUMBER)
        }

        fn less(&mut self, at: u32, lhs: ValueId, rhs: ValueId) -> ValueId {
            self.place(
                at,
                OpKind::Binary {
                    op: BinOp::Lt,
                    lhs,
                    rhs,
                },
                HirType::Bool,
            )
        }

        /// `array[index] = index`.
        fn set(&mut self, at: u32, array: ValueId, index: ValueId, checked: bool) -> ValueId {
            self.place(
                at,
                OpKind::ArraySet {
                    array,
                    index,
                    value: index,
                    checked,
                },
                HirType::Void,
            )
        }

        fn jump(&mut self, from: u32, to: u32) {
            self.blocks[from as usize].terminator = Terminator::Jump {
                target: BlockId(to),
                args: Vec::new(),
            };
        }

        fn branch(&mut self, from: u32, cond: ValueId, then: u32, otherwise: u32) {
            self.blocks[from as usize].terminator = Terminator::Branch {
                cond,
                then_target: BlockId(then),
                then_args: Vec::new(),
                else_target: BlockId(otherwise),
                else_args: Vec::new(),
            };
        }

        fn func(self, name: &str) -> Func {
            Func {
                name: name.to_owned(),
                params: self.params,
                return_type: HirType::Void,
                values: self.values,
                blocks: self.blocks,
                origin: origin(),
                exported: true,
                raises: false,
                initializes_receiver: false,
                async_result: None,
                frame: None,
                abstract_declaration: false,
                obligations: Vec::new(),
                exact: FxHashMap::default(),
                written_return: None,
                result_absent: Absent::Impossible,
                validation: None,
                written_return_elements: Vec::new(),
            }
        }
    }

    fn program(funcs: Vec<Func>) -> Program {
        Program {
            funcs,
            ..Program::default()
        }
    }

    /// Whether a view serves `access` in the program's first function.
    fn serves(program: &Program, access: ValueId) -> bool {
        plan(program).access(&program.funcs[0], access).is_some()
    }

    const XS: ValueId = ValueId(0);
    const ZERO: ValueId = ValueId(1);

    /// `<before>; for (; <first>, 0 < xs.length; ) { xs[0] = 0; <then> }`
    /// over a parameter `xs: number[]` (`XS`), `0` being `ZERO`, beside the
    /// program's other functions `callees`. Returns the program and the store.
    fn looping_with(
        before: Option<OpKind>,
        first: Option<OpKind>,
        then: Option<OpKind>,
        callees: Vec<Func>,
    ) -> (Program, ValueId) {
        let mut b = Build::new(4);
        let xs = b.param(array());
        let zero = b.zero(0);
        assert_eq!((xs, zero), (XS, ZERO));
        if let Some(kind) = before {
            b.place(0, kind, HirType::Void);
        }
        if let Some(kind) = first {
            b.place(1, kind, HirType::Void);
        }
        let length = b.length(1, xs);
        let test = b.less(1, zero, length);
        let store = b.set(2, xs, zero, false);
        if let Some(kind) = then {
            b.place(2, kind, HirType::Void);
        }
        b.jump(0, 1);
        b.branch(1, test, 2, 3);
        b.jump(2, 1);
        let mut funcs = vec![b.func("f")];
        funcs.extend(callees);
        (program(funcs), store)
    }

    fn looping(before: Option<OpKind>, then: Option<OpKind>) -> (Program, ValueId) {
        looping_with(before, None, then, Vec::new())
    }

    fn viewed((program, store): &(Program, ValueId)) -> bool {
        serves(program, *store)
    }

    fn call(callee: &str, args: Vec<ValueId>) -> OpKind {
        OpKind::Call {
            callee: Callee::Direct(callee.to_owned()),
            args,
            frame: None,
        }
    }

    /// `function pure() {}`.
    fn pure() -> Func {
        Build::new(1).func("pure")
    }

    /// The control: nothing in the loop moves the storage, so its store
    /// indexes one load made at the entry.
    #[test]
    fn a_loop_that_cannot_resize_its_array_is_viewed() {
        assert!(viewed(&looping(None, None)));
    }

    /// A call the summaries cannot see may resize any array: a closure call,
    /// whose callee is no one function, and a direct call to a function the
    /// program does not hold.
    #[test]
    fn no_view_across_a_call_the_summaries_cannot_see() {
        for callee in [
            Callee::Closure { slot: 0 },
            Callee::Direct("unseen".to_owned()),
        ] {
            let program = looping(
                None,
                Some(OpKind::Call {
                    callee: callee.clone(),
                    args: vec![ValueId(0)],
                    frame: None,
                }),
            );
            assert!(!viewed(&program), "{callee:?} keeps the storage");
        }
    }

    /// A runtime helper that may store, handed the array, may resize it.
    #[test]
    fn no_view_across_a_helper_that_may_store() {
        let program = looping(
            None,
            Some(OpKind::Call {
                callee: Callee::External("nts_array_push_ref".to_owned()),
                args: vec![ValueId(0), ValueId(1)],
                frame: None,
            }),
        );
        assert!(!viewed(&program));
    }

    /// A function that suspends keeps no view, even where the suspension is
    /// outside the loop: the view would have to survive in a frame that is
    /// saved and restored around it. Inside the loop, other code runs while
    /// it waits.
    #[test]
    fn no_view_in_a_function_that_suspends() {
        let suspension = || OpKind::Await {
            promise: ValueId(1),
            rejects_to: None,
        };
        assert!(!viewed(&looping(Some(suspension()), None)));
        assert!(!viewed(&looping(None, Some(suspension()))));
    }

    /// The header's length read proves a parameter is an array only when
    /// nothing observable comes before it in the header: a call, or a store,
    /// may raise, and the program would then never have read the array. The
    /// same operation in the body changes nothing, so it is the order that
    /// decides, not what the operation may store.
    #[test]
    fn a_header_read_after_a_call_or_store_proves_nothing() {
        for kind in [
            call("pure", Vec::new()),
            OpKind::GlobalSet {
                global: 0,
                value: ZERO,
            },
        ] {
            let (first, store) = looping_with(None, Some(kind.clone()), None, vec![pure()]);
            assert!(!serves(&first, store), "{kind:?} before the read");
            let (then, store) = looping_with(None, None, Some(kind.clone()), vec![pure()]);
            assert!(serves(&then, store), "{kind:?} in the body");
        }
    }

    /// `for (; 0 < xs.length; ) xs[0] = 0` where `xs` is the module binding
    /// `0`, read in the header and again in the body; the entry jumps to the
    /// header, or `branches` to it and past the loop. The body then stores
    /// the binding `rebinds`, if given. Returns the program and the store.
    fn over_binding(branches: bool, rebinds: Option<u32>) -> (Program, ValueId) {
        let mut b = Build::new(4);
        let zero = b.zero(0);
        let enter = b.place(0, OpKind::ConstBool(true), HirType::Bool);
        let read = b.place(1, OpKind::GlobalGet(0), array());
        let length = b.length(1, read);
        let test = b.less(1, zero, length);
        let again = b.place(2, OpKind::GlobalGet(0), array());
        let store = b.set(2, again, zero, false);
        if let Some(global) = rebinds {
            let other = b.place(2, OpKind::GlobalGet(1), array());
            b.place(
                2,
                OpKind::GlobalSet {
                    global,
                    value: other,
                },
                HirType::Void,
            );
        }
        if branches {
            b.branch(0, enter, 1, 3);
        } else {
            b.jump(0, 1);
        }
        b.branch(1, test, 2, 3);
        b.jump(2, 1);
        (program(vec![b.func("f")]), store)
    }

    /// A slot root is proved an array by the header's read, which every way
    /// into the loop reaches only when the entry's one successor is the
    /// header. An entry that may branch past the loop reaches the view's load
    /// on a path where the program reads nothing.
    #[test]
    fn an_entry_that_may_skip_the_loop_makes_no_view_of_a_binding() {
        let (jumps, store) = over_binding(false, None);
        assert!(serves(&jumps, store));
        let (branches, store) = over_binding(true, None);
        assert!(!serves(&branches, store));
    }

    /// A slot root's every read in the loop loads the same array only while
    /// nothing in the loop stores that slot; a store of another binding
    /// leaves it be.
    #[test]
    fn a_loop_that_stores_the_binding_makes_no_view_of_it() {
        let (stores, store) = over_binding(false, Some(0));
        assert!(!serves(&stores, store));
        let (other, store) = over_binding(false, Some(1));
        assert!(serves(&other, store));
    }

    /// How the program meets a parameter `xs` before `for (; 0 < n; ) xs[0] =
    /// 0`, whose header does not read it.
    #[derive(Clone, Copy, Debug)]
    enum Before {
        /// Not at all.
        Unread,
        /// It reads `xs.length` in the entry.
        Read,
        /// `xs` is not a parameter but an array allocated in the entry.
        Allocated,
    }

    fn bounded(before: Before) -> (Program, ValueId) {
        let mut b = Build::new(4);
        let param = b.param(array());
        let bound = b.param(HirType::NUMBER);
        let zero = b.zero(0);
        let xs = match before {
            Before::Unread => param,
            Before::Read => {
                b.length(0, param);
                param
            }
            Before::Allocated => b.place(
                0,
                OpKind::ArrayNew {
                    length: bound,
                    fill: ArrayFill::Holes,
                    region: None,
                },
                array(),
            ),
        };
        let test = b.less(1, zero, bound);
        let store = b.set(2, xs, zero, false);
        b.jump(0, 1);
        b.branch(1, test, 2, 3);
        b.jump(2, 1);
        (program(vec![b.func("f")]), store)
    }

    /// A value root needs the program to have met it as an array on every
    /// way into the loop: a read that dominates the entry, or its
    /// allocation. A loop that may run no iteration never reads it otherwise.
    #[test]
    fn a_value_the_program_has_not_read_before_the_loop_has_no_view() {
        for (before, made) in [
            (Before::Unread, false),
            (Before::Read, true),
            (Before::Allocated, true),
        ] {
            let (program, store) = bounded(before);
            assert_eq!(serves(&program, store), made, "{before:?}");
        }
    }

    /// A checked store at an index the program does not know may append,
    /// which moves the storage; the same store unchecked may not.
    #[test]
    fn a_store_that_may_grow_the_array_makes_no_view() {
        for checked in [false, true] {
            let mut b = Build::new(4);
            let xs = b.param(array());
            let at = b.param(HirType::NUMBER);
            let zero = b.zero(0);
            let length = b.length(1, xs);
            let test = b.less(1, zero, length);
            let store = b.set(2, xs, at, checked);
            b.jump(0, 1);
            b.branch(1, test, 2, 3);
            b.jump(2, 1);
            let built = program(vec![b.func("f")]);
            assert_eq!(serves(&built, store), !checked, "checked: {checked}");
        }
    }

    /// `function <name>(a: number[]) { <body> }`.
    fn taking_array(name: &str, body: impl FnOnce(&mut Build, ValueId, ValueId)) -> Func {
        let mut b = Build::new(1);
        let a = b.param(array());
        let zero = b.zero(0);
        body(&mut b, a, zero);
        b.func(name)
    }

    /// A call to a program function is read through its summary: one whose
    /// body pushes onto the array it is handed moves the storage, and one
    /// that only writes an element of it does not.
    #[test]
    fn a_callee_that_pushes_makes_no_view() {
        let grow = taking_array("grow", |b, a, zero| {
            b.place(
                0,
                OpKind::Call {
                    callee: Callee::External("nts_array_push_ref".to_owned()),
                    args: vec![a, zero],
                    frame: None,
                },
                HirType::Void,
            );
        });
        let keep = taking_array("keep", |b, a, zero| {
            b.set(0, a, zero, false);
        });
        let (grows, store) = looping_with(None, None, Some(call("grow", vec![XS])), vec![grow]);
        assert!(!serves(&grows, store));
        let (keeps, store) = looping_with(None, None, Some(call("keep", vec![XS])), vec![keep]);
        assert!(serves(&keeps, store));
    }

    /// `for (; 0 < xs.length; ) { <outer>; for (; 0 < xs.length; ) xs[0] = 0; }`
    /// over a parameter `xs`, a parameter `ys` beside it. Returns the program
    /// and the inner loop's store.
    fn nested(outer: impl FnOnce(&mut Build, ValueId, ValueId)) -> (Program, ValueId) {
        // b0 enters b1, the outer header, whose body b2 enters b3, the inner
        // header; b4 is the inner body, b5 the inner exit and the outer
        // latch, b6 the outer exit.
        let mut b = Build::new(7);
        let xs = b.param(array());
        let ys = b.param(array());
        let zero = b.zero(0);
        let length = b.length(1, xs);
        let test = b.less(1, zero, length);
        outer(&mut b, ys, zero);
        let length = b.length(3, xs);
        let inner = b.less(3, zero, length);
        let store = b.set(4, xs, zero, false);
        b.jump(0, 1);
        b.branch(1, test, 2, 6);
        b.jump(2, 3);
        b.branch(3, inner, 4, 5);
        b.jump(4, 3);
        b.jump(5, 1);
        (program(vec![b.func("f")]), store)
    }

    /// An outer loop's view serves the loops inside it, and an access it
    /// serves is not viewed again inside. Where the outer loop resizes some
    /// array, it has none, and the inner loop, which resizes nothing, gets
    /// its own.
    #[test]
    fn an_outer_view_serves_the_inner_loop_unless_the_outer_resizes() {
        let (quiet, store) = nested(|_, _, _| {});
        let views = plan(&quiet);
        let views = views.of(&quiet.funcs[0]).expect("a view");
        assert_eq!(views.views.len(), 1);
        assert_eq!(
            views.access(store).map(|(_, view)| view.at),
            Some(BlockId(0))
        );

        let (resizing, store) = nested(|b, ys, zero| {
            b.place(
                2,
                OpKind::Call {
                    callee: Callee::External("nts_array_push_ref".to_owned()),
                    args: vec![ys, zero],
                    frame: None,
                },
                HirType::Void,
            );
        });
        let views = plan(&resizing);
        let views = views.of(&resizing.funcs[0]).expect("an inner view");
        assert_eq!(views.views.len(), 1);
        assert_eq!(
            views.access(store).map(|(_, view)| view.at),
            Some(BlockId(2))
        );
    }

    /// A backend that edits a body plans the edit, not the body it was
    /// given: a store before the header's read that the edit removed no
    /// longer stands between the entry and that read.
    #[test]
    fn an_edited_body_is_planned_as_edited() {
        let rebinding = OpKind::GlobalSet {
            global: 0,
            value: ZERO,
        };
        let (program, store) = looping_with(None, Some(rebinding), None, Vec::new());
        assert!(!serves(&program, store));
        let mut edited = program.funcs[0].clone();
        let header = &mut edited.blocks[1].ops;
        let removed = header.remove(0);
        assert!(matches!(
            edited.values[removed.0 as usize].kind,
            OpKind::GlobalSet { .. }
        ));
        let planner = Planner::new(&program);
        assert!(planner.plan(&edited).access(store).is_some());
        assert!(planner.plan(&program.funcs[0]).access(store).is_none());
    }
}
