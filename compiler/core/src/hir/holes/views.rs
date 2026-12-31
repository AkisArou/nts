//! Which element types one array may be seen under.
//!
//! [`super::holey`] decides holes by element type, and an array of references
//! is not confined to one. `verify::compatible` lets two references stand for
//! each other however their types relate, and an array of them with them: a
//! `Sub[]` passes where a `Base[]` is wanted, at a call, a store, a return or
//! a block's edge, with no conversion between. An array grown through `Base[]`
//! is then read through `Sub[]`, whose reads a packed type leaves unchecked.
//!
//! So every place a value meets a slot of another type joins the element types
//! at matching positions inside the two (an array's element, a promise's or a
//! collection's payload, an object's fields by position, which is how base-first
//! layout reads them), and holes are decided for a joined class at once. Two
//! array element types join only where their arrays can be one object: both
//! references, or the same type. Every other meeting of two arrays is a
//! conversion, which a holey array reaches only through the stop before an
//! operation that does not know holes (`nts_array_dense`). An
//! erased value can come back as any type it is compatible with, so each type
//! erased meets each compatible type unerased, the same way.
//!
//! The match over operations has no wildcard arm, so a new operation decides
//! here what it does with the types it moves.

use super::super::{
    Callee, Func, HirType, Layout, ManagedType, Op, OpKind, Program, Terminator, ValueId,
    verify::compatible,
};
use nts_semantic_schema::TypeId;
use rustc_hash::{FxHashMap, FxHashSet};

/// The element types one array may be seen under, as disjoint classes.
pub(super) struct Views<'p> {
    program: &'p Program,
    funcs: FxHashMap<&'p str, &'p Func>,
    /// Each dispatch slot's implementations, for a virtual or closure call.
    slots: FxHashMap<u32, Vec<&'p Func>>,
    layouts: FxHashMap<TypeId, &'p Layout>,
    /// Object types holding an array at some depth: only a type that holds one
    /// can relate two element types, so only such a type is erased or
    /// unerased here.
    holders: FxHashSet<TypeId>,
    index: FxHashMap<HirType, usize>,
    parent: Vec<usize>,
    joined: FxHashSet<(HirType, HirType)>,
    /// The types of values erased, and of values unerased.
    erased: FxHashSet<HirType>,
    unerased: FxHashSet<HirType>,
}

impl<'p> Views<'p> {
    /// Every edge of the program, joined.
    pub(super) fn of(program: &'p Program) -> Self {
        let funcs: FxHashMap<&str, &Func> = program
            .funcs
            .iter()
            .map(|func| (func.name.as_str(), func))
            .collect();
        let mut slots: FxHashMap<u32, Vec<&Func>> = FxHashMap::default();
        let mut layouts = FxHashMap::default();
        for layout in &program.layouts {
            for (slot, name) in &layout.methods {
                if let Some(func) = funcs.get(name.as_str()) {
                    slots.entry(*slot).or_default().push(*func);
                }
            }
            for ty in &layout.types {
                layouts.insert(*ty, layout);
            }
        }
        let mut holders = FxHashSet::default();
        let mut known = usize::MAX;
        while known != holders.len() {
            known = holders.len();
            for layout in &program.layouts {
                if !layout.types.iter().all(|ty| holders.contains(ty))
                    && layout
                        .fields
                        .iter()
                        .any(|field| holds_an_array(&field.ty, &holders))
                {
                    holders.extend(layout.types.iter().copied());
                }
            }
        }
        let mut views = Self {
            program,
            funcs,
            slots,
            layouts,
            holders,
            index: FxHashMap::default(),
            parent: Vec::new(),
            joined: FxHashSet::default(),
            erased: FxHashSet::default(),
            unerased: FxHashSet::default(),
        };
        for func in &program.funcs {
            for block in &func.blocks {
                for &id in &block.ops {
                    views.op(func, func.value(id));
                }
                views.terminator(func, &block.terminator);
            }
        }
        // A pairing can meet an erased field of one type against a typed
        // one of the other, which erases or unerases once more: to a fixpoint.
        let mut sizes = (0, 0);
        while sizes != (views.erased.len(), views.unerased.len()) {
            sizes = (views.erased.len(), views.unerased.len());
            let erased: Vec<HirType> = views.erased.iter().cloned().collect();
            let unerased: Vec<HirType> = views.unerased.iter().cloned().collect();
            for one in &erased {
                for other in &unerased {
                    if shape(one) == shape(other)
                        && compatible(one, other)
                        && compatible(other, one)
                    {
                        views.join(one, other);
                    }
                }
            }
        }
        views
    }

    /// Every element type in the class of one of `grown`.
    pub(super) fn holding(mut self, grown: &FxHashSet<HirType>) -> FxHashSet<HirType> {
        let grown_nodes: Vec<usize> = grown
            .iter()
            .filter_map(|ty| self.index.get(ty).copied())
            .collect();
        let roots: FxHashSet<usize> = grown_nodes
            .into_iter()
            .map(|node| self.find(node))
            .collect();
        let mut holding = grown.clone();
        let nodes: Vec<(HirType, usize)> = self
            .index
            .iter()
            .map(|(ty, node)| (ty.clone(), *node))
            .collect();
        for (ty, node) in nodes {
            if roots.contains(&self.find(node)) {
                holding.insert(ty);
            }
        }
        holding
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one arm per operation and no wildcard, so a new one is decided here"
    )]
    fn op(&mut self, func: &Func, op: &Op) {
        let ty = |value: &ValueId| &func.value(*value).ty;
        match &op.kind {
            OpKind::Convert(value)
            | OpKind::FieldView { value, .. }
            | OpKind::OptionalPayload(value)
            | OpKind::Optional { payload: value, .. } => self.join(ty(value), &op.ty),
            OpKind::Param(at) => {
                if let Some(param) = func.params.get(*at as usize) {
                    self.join(&param.ty, &op.ty);
                }
            }
            OpKind::Erase { value, .. } => self.erase(ty(value)),
            OpKind::Unerase { .. } => self.unerase(&op.ty),
            OpKind::ArrayGet { array, .. } => {
                if let Some(element) = element(ty(array)) {
                    self.join(element, &op.ty);
                }
            }
            OpKind::ArraySet { array, value, .. } => {
                if let Some(element) = element(ty(array)) {
                    self.join(ty(value), element);
                }
            }
            OpKind::GlobalGet(global) => {
                if let Some(slot) = self.program.globals.get(*global as usize) {
                    self.join(&slot.ty, &op.ty);
                }
            }
            OpKind::GlobalSet { global, value } => {
                if let Some(slot) = self.program.globals.get(*global as usize) {
                    self.join(ty(value), &slot.ty);
                }
            }
            OpKind::FieldGet { object, field } => {
                if let Some(slot) = self.field_of(ty(object), *field) {
                    self.join(&slot, &op.ty);
                }
            }
            OpKind::FieldSet {
                object,
                field,
                value,
            } => {
                if let Some(slot) = self.field_of(ty(object), *field) {
                    self.join(ty(value), &slot);
                }
            }
            OpKind::SharedFieldGet { arms, field, .. } => {
                for arm in arms {
                    if let Some(slot) = self.field(*arm, *field) {
                        self.join(&slot, &op.ty);
                    }
                }
            }
            OpKind::OpenFieldGet { arms, .. } => {
                for arm in arms {
                    if let Some(slot) = self.field(arm.ty, arm.field) {
                        self.join(&slot, &op.ty);
                    }
                }
            }
            OpKind::OpenFieldSet { arms, value, .. } => {
                for arm in arms {
                    if let Some(slot) = self.field(arm.ty, arm.field) {
                        self.join(ty(value), &slot);
                    }
                }
            }
            OpKind::Return(Some(value)) => self.join(ty(value), &func.return_type),
            OpKind::Await { promise, .. } => {
                if let HirType::Managed(ManagedType::Promise(payload)) = ty(promise) {
                    self.join(payload, &op.ty);
                }
            }
            OpKind::Call { callee, args, .. } => self.call(func, op, callee, args),
            // A reaction runs through its dispatch slot with the payload.
            OpKind::PromiseSubscribe { promise, slot, .. } => {
                if let HirType::Managed(ManagedType::Promise(payload)) = ty(promise) {
                    let payload = (**payload).clone();
                    for target in self.slots.get(slot).cloned().unwrap_or_default() {
                        for param in &target.params {
                            self.join(&payload, &param.ty);
                        }
                    }
                }
            }
            // A value handed out to a consumer this program does not type, and
            // the value it resumes with: the same as an erasure and its return.
            OpKind::Yield { value } => {
                if let Some(value) = value {
                    self.erase(ty(value));
                }
                self.unerase(&op.ty);
            }
            OpKind::Suspend { promise, .. } => {
                if let Some(promise) = promise {
                    self.erase(ty(promise));
                }
                self.unerase(&op.ty);
            }
            // An operation on values whose result may be one of them.
            OpKind::Binary { lhs, rhs, .. } => {
                self.join(ty(lhs), &op.ty);
                self.join(ty(rhs), &op.ty);
            }
            OpKind::Unary { operand, .. } => self.join(ty(operand), &op.ty),
            // Nothing an array of references is moved through: constants,
            // native memory, strings, tests and counts.
            OpKind::StringFragment { .. }
            | OpKind::ConcatParts(_)
            | OpKind::Validation(_)
            | OpKind::OptionalDefined(_)
            | OpKind::ConstHandle(_)
            | OpKind::NativeLoad { .. }
            | OpKind::NativeStore { .. }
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
            | OpKind::NativeBitStore { .. }
            | OpKind::NativeCopy { .. }
            | OpKind::NativeBridge { .. }
            | OpKind::NativeBlock { .. }
            | OpKind::DelegateInvoke { .. }
            | OpKind::BlockParam(_)
            | OpKind::ConstInt(_)
            | OpKind::ConstFloat(_)
            | OpKind::DispatchSlot(_)
            | OpKind::OwnFrame
            | OpKind::ConstBool(_)
            | OpKind::ConstString(_)
            | OpKind::RegExpMatcher(_)
            | OpKind::Provided(_)
            | OpKind::ConstTemplate { .. }
            | OpKind::TagOf { .. }
            | OpKind::ArrayNew { .. }
            | OpKind::RecordSlot { .. }
            | OpKind::RecordField { .. }
            | OpKind::Length(_)
            | OpKind::IndexPresent { .. }
            | OpKind::KeyIndex { .. }
            | OpKind::Retain(_)
            | OpKind::Release(_)
            | OpKind::StringUnitAt { .. }
            | OpKind::ConstNull
            | OpKind::ConstUndefined
            | OpKind::RefusedString
            | OpKind::ObjectNew { .. }
            | OpKind::CellReady { .. }
            | OpKind::ClosureStatic
            | OpKind::InstanceOf { .. }
            | OpKind::ViewOfClass { .. }
            | OpKind::Return(None) => {}
        }
    }

    /// A call's arguments meet its callee's parameters and its result the
    /// callee's return, for every callee it may reach. A runtime helper keeps
    /// an array's element type, so the arrays it is given and gives back, and
    /// their elements, meet each other.
    fn call(&mut self, func: &Func, op: &Op, callee: &Callee, args: &[ValueId]) {
        let targets: Vec<&Func> = match callee {
            Callee::Direct(name) => self.funcs.get(name.as_str()).copied().into_iter().collect(),
            Callee::Virtual { slot, declared } => self
                .funcs
                .get(declared.as_str())
                .copied()
                .into_iter()
                .chain(self.slots.get(slot).cloned().unwrap_or_default())
                .collect(),
            Callee::Closure { slot } => self.slots.get(slot).cloned().unwrap_or_default(),
            Callee::External(_) | Callee::Native(_) => {
                let mut moved: Vec<HirType> = args
                    .iter()
                    .map(|arg| func.value(*arg).ty.clone())
                    .chain(std::iter::once(op.ty.clone()))
                    .collect();
                let elements: Vec<HirType> = moved.iter().filter_map(element).cloned().collect();
                moved.extend(elements);
                moved.retain(|ty| element(ty).is_some());
                for (at, one) in moved.iter().enumerate() {
                    for other in &moved[at + 1..] {
                        if compatible(one, other) && compatible(other, one) {
                            self.join(one, other);
                        }
                    }
                }
                return;
            }
        };
        for target in targets {
            for (arg, param) in args.iter().zip(&target.params) {
                self.join(&func.value(*arg).ty, &param.ty);
            }
            self.join(&target.return_type, &op.ty);
        }
    }

    fn terminator(&mut self, func: &Func, terminator: &Terminator) {
        let edge = |views: &mut Self, target: super::super::BlockId, args: &[ValueId]| {
            let Some(block) = func.blocks.get(target.0 as usize) else {
                return;
            };
            for (arg, param) in args.iter().zip(&block.params) {
                views.join(&func.value(*arg).ty, &func.value(*param).ty);
            }
        };
        match terminator {
            Terminator::Return(Some(value)) => {
                self.join(&func.value(*value).ty, &func.return_type);
            }
            Terminator::Jump { target, args } => edge(self, *target, args),
            Terminator::Branch {
                then_target,
                then_args,
                else_target,
                else_args,
                ..
            } => {
                edge(self, *then_target, then_args);
                edge(self, *else_target, else_args);
            }
            Terminator::Return(None) | Terminator::Unreachable | Terminator::FellThrough => {}
        }
    }

    /// A value of `found` meets a slot of `want`: the element types at each
    /// position inside the two are one array's.
    fn join(&mut self, found: &HirType, want: &HirType) {
        if found == want || !self.joined.insert((found.clone(), want.clone())) {
            return;
        }
        match (found, want) {
            (HirType::PossiblyUndefined(found), _) => self.join(found, want),
            (_, HirType::PossiblyUndefined(want)) => self.join(found, want),
            (HirType::Erased, _) => self.unerase(want),
            (_, HirType::Erased) => self.erase(found),
            (HirType::Managed(found), HirType::Managed(want)) => match (found, want) {
                (ManagedType::Array(one), ManagedType::Array(other)) => {
                    if one_storage(one, other) {
                        self.union(one, other);
                    }
                    self.join(one, other);
                }
                (ManagedType::Promise(one), ManagedType::Promise(other))
                | (ManagedType::Set(one), ManagedType::Set(other)) => self.join(one, other),
                (ManagedType::Map(key, value), ManagedType::Map(other_key, other_value))
                | (ManagedType::Table(key, value), ManagedType::Table(other_key, other_value)) => {
                    self.join(key, other_key);
                    self.join(value, other_value);
                }
                (ManagedType::Object(one), ManagedType::Object(other)) => {
                    let (Some(one), Some(other)) = (
                        self.layouts.get(one).copied(),
                        self.layouts.get(other).copied(),
                    ) else {
                        return;
                    };
                    for (field, other_field) in one.fields.iter().zip(&other.fields) {
                        self.join(&field.ty, &other_field.ty);
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }

    fn erase(&mut self, ty: &HirType) {
        if holds_an_array(ty, &self.holders) {
            self.erased.insert(ty.clone());
        }
    }

    fn unerase(&mut self, ty: &HirType) {
        if holds_an_array(ty, &self.holders) {
            self.unerased.insert(ty.clone());
        }
    }

    fn field_of(&self, object: &HirType, field: u32) -> Option<HirType> {
        match object {
            HirType::Managed(ManagedType::Object(ty)) => self.field(*ty, field),
            HirType::PossiblyUndefined(payload) => self.field_of(payload, field),
            _ => None,
        }
    }

    fn field(&self, ty: TypeId, field: u32) -> Option<HirType> {
        self.layouts
            .get(&ty)
            .and_then(|layout| layout.fields.get(field as usize))
            .map(|field| field.ty.clone())
    }

    fn node(&mut self, ty: &HirType) -> usize {
        if let Some(node) = self.index.get(ty) {
            return *node;
        }
        let node = self.parent.len();
        self.parent.push(node);
        self.index.insert(ty.clone(), node);
        node
    }

    fn find(&mut self, node: usize) -> usize {
        let mut root = node;
        while self.parent[root] != root {
            root = self.parent[root];
        }
        let mut current = node;
        while self.parent[current] != root {
            let next = self.parent[current];
            self.parent[current] = root;
            current = next;
        }
        root
    }

    fn union(&mut self, one: &HirType, other: &HirType) {
        let (one, other) = (self.node(one), self.node(other));
        let (one, other) = (self.find(one), self.find(other));
        if one != other {
            self.parent[other] = one;
        }
    }
}

/// Whether a type holds an array at some depth, through the object types in
/// `holders`.
fn holds_an_array(ty: &HirType, holders: &FxHashSet<TypeId>) -> bool {
    match ty {
        HirType::PossiblyUndefined(payload) => holds_an_array(payload, holders),
        HirType::Managed(managed) => match managed {
            ManagedType::Array(_) => true,
            ManagedType::Promise(payload) | ManagedType::Set(payload) => {
                holds_an_array(payload, holders)
            }
            ManagedType::Map(key, value) | ManagedType::Table(key, value) => {
                holds_an_array(key, holders) || holds_an_array(value, holders)
            }
            ManagedType::Object(object) => holders.contains(object),
            _ => false,
        },
        _ => false,
    }
}

/// Which of [`Views::join`]'s arms two types could meet in: only types of one
/// shape relate anything.
fn shape(ty: &HirType) -> Option<std::mem::Discriminant<ManagedType>> {
    match ty {
        HirType::PossiblyUndefined(payload) => shape(payload),
        HirType::Managed(managed) => Some(std::mem::discriminant(managed)),
        _ => None,
    }
}

/// Whether arrays of these two element types can be one array. An array's
/// element width is its storage (`verify::compatible`), so a `number[]` met
/// where an `unknown[]` is wanted is converted, never aliased: two objects,
/// and a hole in one is not in the other. Only references, whose slots are
/// all one pointer whatever the type says, can stand for each other with
/// nothing between. Joining across storages put `number[]` and `unknown[]` in
/// a grown reference class, and their reads then took a reference's hole
/// check, which C refused to compile.
///
/// A managed slot is one pointer, `undefined` beside a reference included (its
/// null), which is the slot `nts_array_set_length_ref` grows with the hole.
fn one_storage(one: &HirType, other: &HirType) -> bool {
    one == other || (one.is_managed() && other.is_managed())
}

fn element(ty: &HirType) -> Option<&HirType> {
    match ty {
        HirType::Managed(ManagedType::Array(element)) => Some(element),
        _ => None,
    }
}
