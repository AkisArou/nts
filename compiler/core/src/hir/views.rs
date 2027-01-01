//! Which typed-array kinds own their buffers.
//!
//! A view reads its element out of its buffer's bytes. A backend whose memory is
//! bytes (C, LLVM) loads any width at any offset, so the question never arises.
//! One whose arrays are typed (Wasm GC) stores the buffer as a byte array and
//! assembles a `Float64Array` element from eight bytes, three to eight times
//! node's cost per read -- unless it knows nothing else ever sees those bytes,
//! in which case it can store the elements as an array of their own type.
//!
//! [`owned_view_kinds`] answers that per element kind, program-wide: the kinds
//! whose every view owns its buffer outright. It is the same shape of answer
//! `hir::elements` gives for `number[]` storage, coarse and correct rather than
//! convenient: one exposed `Float64Array` anywhere costs every `Float64Array` in
//! the program the typed storage.
//!
//! # What exposes a kind
//!
//! A view of kind K is private when nothing but views of kind K can reach its
//! bytes. The ways out are all visible in a whole program:
//!
//! - its buffer came from anywhere but an `ArrayBuffer` allocated right there
//!   whose only other uses read its length or compare it with `null`: a buffer
//!   passed in, stored, returned, sliced, resized or transferred is reachable as
//!   bytes;
//! - one buffer with views of two kinds;
//! - `.buffer`, or the bytes of a view handed to native code;
//! - a view produced by a helper this does not know to allocate privately;
//! - a view erased (anything can ask an erased value for its `.buffer`), or a
//!   parameter or result of an exported function (the host holds the other end);
//! - a view used anywhere a wider type is expected. `bytesIn(view:
//!   ArrayBufferView)` called with a `Uint8Array` is a call with no conversion
//!   in it, and the callee's `.buffer` is then asked of a type with no kind.
//!   So every use is judged: it must touch the view's elements or geometry,
//!   compare it, or move it somewhere typed exactly as a view of its kind.
//!
//! `slice` copies into a fresh buffer and `subarray` shares the buffer at the
//! same kind, so neither exposes anything.

use rustc_hash::{FxHashMap, FxHashSet};

use super::{
    Callee, ClassTest, Func, HirType, ManagedType, OpKind, Program, TypeId, ValueId, operands_of,
    operands_of_terminator,
};

mod extent;

pub(super) const OUT_OF_BOUNDS: &str = "nts_view_out_of_bounds";

/// A declaration alone cannot make a view. Only keep a species test for a
/// class that a reachable allocation, or a published constructor, can make.
pub(super) fn settle_species_tests(program: &mut Program) -> bool {
    if !program
        .funcs
        .iter()
        .flat_map(|func| &func.values)
        .any(|op| {
            matches!(
                op.kind,
                OpKind::InstanceOf {
                    test: ClassTest::ViewSpecies,
                    ..
                }
            )
        })
    {
        return false;
    }
    let mut supplied = FxHashSet::default();
    for class in constructions(program) {
        let mut current = Some(class);
        while let Some(class) = current.filter(|class| supplied.insert(*class)) {
            current = program.view_classes.get(class).and_then(|view| view.base);
        }
    }
    for op in program.funcs.iter_mut().flat_map(|func| &mut func.values) {
        if let OpKind::InstanceOf { classes, test, .. } = &mut op.kind
            && *test == ClassTest::ViewSpecies
        {
            classes.retain(|class| supplied.contains(class));
            *test = ClassTest::Class;
            if classes.is_empty() {
                op.kind = OpKind::ConstBool(false);
            }
        }
    }
    true
}

/// The view classes a reachable operation, or a host, makes an instance of.
pub(super) fn constructions(program: &Program) -> impl Iterator<Item = TypeId> + '_ {
    let made = program.funcs.iter().flat_map(|func| {
        func.placed().filter_map(|op| match op.kind {
            OpKind::ViewOfClass { class, .. } => Some(class),
            _ => None,
        })
    });
    let open = super::reachable::host_may_reenter_after_uncaught(program);
    let published = program
        .view_classes
        .iter()
        .filter(move |view| {
            open && program
                .public_api
                .iter()
                .any(|(name, _)| *name == view.name)
        })
        .map(|view| view.class);
    made.chain(published)
}

/// A constructed view starts in bounds. A method or copying constructor only
/// tests a view again where a reachable operation can move a buffer or the host
/// can supply one. Under the same conditions, view construction can omit the
/// alignment check when all the program's buffer producers supply whole elements.
pub(super) fn fold_validation(program: &mut Program) -> bool {
    let checks = |kind: &OpKind| calls_runtime(kind, OUT_OF_BOUNDS);
    let method_checks = program
        .funcs
        .iter()
        .any(|func| func.values.iter().any(|value| checks(&value.kind)));
    let extent_checks = extent::checks(program);
    if (!method_checks && extent_checks.is_empty()) || can_have_invalid_view(program) {
        return false;
    }
    let folded_extent = extent::fold(program, extent_checks);
    if !method_checks {
        return folded_extent;
    }
    for value in program.funcs.iter_mut().flat_map(|func| &mut func.values) {
        if checks(&value.kind) {
            value.kind = OpKind::ConstBool(false);
        }
    }
    true
}

fn calls_runtime(kind: &OpKind, helper: &str) -> bool {
    matches!(kind, OpKind::Call { callee: Callee::External(name), .. } if name == helper)
}

fn can_have_invalid_view(program: &Program) -> bool {
    let outside = super::reachable::array_layout_entries(program);
    let mut visited = FxHashSet::default();
    for func in &program.funcs {
        if outside.contains(func.name.as_str())
            && func
                .params
                .iter()
                .map(|param| &param.ty)
                .chain(std::iter::once(&func.return_type))
                .any(|ty| can_hold_buffer(program, ty, &mut visited))
        {
            return true;
        }
        for &at in func.blocks.iter().flat_map(|block| &block.ops) {
            let value = func.value(at);
            // A tagged value can supply a view only through a projection.
            // Erased parameters of unrelated runtime callbacks are common.
            if matches!(value.kind, OpKind::Unerase { .. })
                && can_hold_buffer(program, &value.ty, &mut visited)
            {
                return true;
            }
            let OpKind::Call {
                callee: Callee::External(name),
                args,
                ..
            } = &value.kind
            else {
                continue;
            };
            if matches!(
                name.as_str(),
                "nts_buffer_new_resizable" | "nts_buffer_transfer" | "nts_buffer_resize"
            ) || (program.foreign.contains_key(name)
                && std::iter::once(&value.ty)
                    .chain(args.iter().map(|&arg| &func.value(arg).ty))
                    .any(|ty| can_hold_buffer(program, ty, &mut visited)))
            {
                return true;
            }
        }
    }
    false
}

fn can_hold_buffer(program: &Program, ty: &HirType, visited: &mut FxHashSet<TypeId>) -> bool {
    match ty {
        HirType::Managed(
            ManagedType::Buffer
            | ManagedType::View(_)
            | ManagedType::AnyView
            | ManagedType::DataView,
        ) => true,
        HirType::Managed(
            ManagedType::Array(held) | ManagedType::Promise(held) | ManagedType::Set(held),
        ) => can_hold_buffer(program, held, visited),
        HirType::Managed(ManagedType::Map(key, value) | ManagedType::Table(key, value)) => {
            can_hold_buffer(program, key, visited) || can_hold_buffer(program, value, visited)
        }
        HirType::Managed(ManagedType::Object(class)) if visited.insert(*class) => {
            program.layout(*class).is_some_and(|layout| {
                layout
                    .fields
                    .iter()
                    .any(|field| can_hold_buffer(program, &field.ty, visited))
            })
        }
        _ => false,
    }
}

/// The two view allocations share their geometry and differ in their printer.
#[must_use]
pub fn is_view_constructor(name: &str) -> bool {
    matches!(name, "nts_view_new" | "nts_bigint_view_new")
}

/// Helpers that take a view and touch only its elements or its own geometry.
const ELEMENTWISE: &[&str] = &[
    "nts_bigint_view_copy",
    "nts_bigint_view_element",
    "nts_bigint_view_fill",
    "nts_bigint_view_join_bounded",
    "nts_bigint_view_sort_signed",
    "nts_bigint_view_sort_unsigned",
    "nts_view_length",
    "nts_view_byte_length",
    "nts_view_byte_offset",
    "nts_view_get",
    "nts_view_set",
    "nts_view_fill",
    "nts_view_copy_within",
    "nts_view_join_bounded",
    "nts_view_slice",
    "nts_view_subarray",
    "nts_view_like",
    "nts_view_sort",
    OUT_OF_BOUNDS,
];

/// Helpers that take an `ArrayBuffer` and read only what it is, never its bytes.
const BUFFER_QUERIES: &[&str] = &[
    "nts_buffer_byte_length",
    "nts_buffer_max_byte_length",
    "nts_buffer_detached",
    "nts_buffer_resizable",
];

/// Helpers that return a view over a buffer nothing else holds.
const PRIVATE_VIEWS: &[&str] = &["nts_view_slice", "nts_view_subarray", "nts_view_like"];

/// The count a typed array was made with, which is its length until its buffer
/// moves: `new Uint8Array(4096)`, `new Uint8Array(buffer, 0, n)`, and what
/// `map` fills. The lowering has already refused every construction whose
/// offset and length do not fit the buffer. `None` for one that follows its
/// buffer's length, and for any other value.
pub(super) fn made_length(func: &Func, view: ValueId) -> Option<ValueId> {
    let OpKind::Call {
        callee: Callee::External(name),
        args,
        ..
    } = &func.values[view.0 as usize].kind
    else {
        return None;
    };
    match (name.as_str(), &args[..]) {
        ("nts_view_new" | "nts_bigint_view_new", &[_, _, length, _, tracking])
            if matches!(
                func.values[tracking.0 as usize].kind,
                OpKind::ConstBool(false)
            ) =>
        {
            Some(length)
        }
        ("nts_view_like", &[_, length]) => Some(length),
        _ => None,
    }
}

/// The element kinds whose every view owns its buffer: no other kind, no
/// `.buffer`, no erasure and no host can reach its bytes.
#[must_use]
pub fn owned_view_kinds(program: &Program) -> FxHashSet<super::builtin::ElementKind> {
    let mut seen: FxHashSet<super::builtin::ElementKind> = FxHashSet::default();
    let mut exposed: FxHashSet<super::builtin::ElementKind> = FxHashSet::default();
    let funcs: FxHashMap<&str, &Func> = program
        .funcs
        .iter()
        .map(|func| (func.name.as_str(), func))
        .collect();
    let outside = super::reachable::outside_callers(program);
    for func in &program.funcs {
        let called_from_outside = outside.contains(func.name.as_str());
        exposes(
            program,
            &funcs,
            func,
            called_from_outside,
            &mut seen,
            &mut exposed,
        );
    }
    seen.retain(|kind| !exposed.contains(kind));
    seen
}

/// The element type of a view, or `None` for anything else.
fn kind(ty: &HirType) -> Option<super::builtin::ElementKind> {
    match ty {
        HirType::Managed(ManagedType::View(element)) => Some(*element),
        _ => None,
    }
}

fn exposes(
    program: &Program,
    funcs: &FxHashMap<&str, &Func>,
    func: &Func,
    called_from_outside: bool,
    seen: &mut FxHashSet<super::builtin::ElementKind>,
    exposed: &mut FxHashSet<super::builtin::ElementKind>,
) {
    let kind_of = |value: ValueId| kind(&func.values[value.0 as usize].ty);
    if called_from_outside {
        for param in &func.params {
            exposed.extend(kind(&param.ty));
        }
        exposed.extend(kind(&func.return_type));
    }
    let readers = uses_of(func);
    for op in &func.values {
        let produced = kind(&op.ty);
        seen.extend(produced);
        // Where a view comes from: its buffer must be its own.
        if let Some(k) = produced
            && let OpKind::Call {
                callee: Callee::External(name),
                args,
                ..
            } = &op.kind
        {
            let private = if is_view_constructor(name) {
                args.first()
                    .is_some_and(|&buffer| private_buffer(func, &readers, buffer, k))
            } else {
                PRIVATE_VIEWS.contains(&name.as_str())
            };
            if !private {
                exposed.insert(k);
            }
        }
    }
    // Where a view goes: every use must keep it a view of its own kind.
    for block in &func.blocks {
        for &at in &block.ops {
            let user = &func.values[at.0 as usize].kind;
            for operand in operands_of(user) {
                if let Some(k) = kind_of(operand)
                    && !keeps(program, funcs, func, user, operand, k)
                {
                    exposed.insert(k);
                }
            }
        }
        for (at, operand) in flows(&block.terminator) {
            if let Some(k) = kind_of(operand) {
                let expected = match at {
                    Flow::Return => func.return_type.clone(),
                    Flow::Into(target, position) => func.blocks[target]
                        .params
                        .get(position)
                        .map_or(HirType::Void, |param| {
                            func.values[param.0 as usize].ty.clone()
                        }),
                };
                if kind(&expected) != Some(k) {
                    exposed.insert(k);
                }
            }
        }
    }
}

/// Whether `user` keeps `view`, a view of kind `k`, a view of its own kind:
/// it reads or writes its elements, asks its geometry, compares it, or moves
/// it somewhere typed exactly so. A view used where a wider type is wanted --
/// an `ArrayBufferView` parameter, a field of `unknown` -- leaves no op behind
/// to judge, and its `.buffer` is then asked of a type with no kind.
fn keeps(
    program: &Program,
    funcs: &FxHashMap<&str, &Func>,
    func: &Func,
    user: &OpKind,
    view: ValueId,
    k: super::builtin::ElementKind,
) -> bool {
    let typed = |ty: &HirType| kind(ty) == Some(k);
    match user {
        OpKind::ArrayGet { array, .. } => *array == view,
        OpKind::ArraySet { array, value, .. } => {
            *array == view && *value != view
                || *value == view
                    && matches!(&func.values[array.0 as usize].ty,
                        HirType::Managed(ManagedType::Array(element)) if typed(element))
        }
        OpKind::Binary { op, .. } => matches!(op, super::BinOp::Eq | super::BinOp::Ne),
        OpKind::Call {
            callee: Callee::External(name),
            ..
        } => ELEMENTWISE.contains(&name.as_str()),
        OpKind::Call {
            callee: Callee::Direct(name),
            args,
            ..
        } => funcs.get(name.as_str()).is_some_and(|callee| {
            args.iter()
                .enumerate()
                .filter(|(_, a)| **a == view)
                .all(|(at, _)| callee.params.get(at).is_some_and(|param| typed(&param.ty)))
        }),
        OpKind::FieldSet {
            object,
            field,
            value,
        } => {
            *value == view
                && *object != view
                && match &func.values[object.0 as usize].ty {
                    HirType::Managed(ManagedType::Object(ty)) => program
                        .layout(*ty)
                        .and_then(|layout| layout.fields.get(*field as usize))
                        .is_some_and(|slot| typed(&slot.ty)),
                    _ => false,
                }
        }
        OpKind::GlobalSet { global, .. } => program
            .globals
            .get(*global as usize)
            .is_some_and(|slot| typed(&slot.ty)),
        _ => false,
    }
}

/// Where a terminator sends a value: back to the caller, or into a block's
/// parameter at a position.
#[derive(Clone, Copy)]
enum Flow {
    Return,
    Into(usize, usize),
}

fn flows(terminator: &super::Terminator) -> Vec<(Flow, ValueId)> {
    use super::Terminator;
    let into = |target: &super::BlockId, args: &[ValueId]| {
        args.iter()
            .enumerate()
            .map(|(at, value)| (Flow::Into(target.0 as usize, at), *value))
            .collect::<Vec<_>>()
    };
    match terminator {
        Terminator::Return(Some(value)) => vec![(Flow::Return, *value)],
        Terminator::Jump { target, args } => into(target, args),
        Terminator::Branch {
            then_target,
            then_args,
            else_target,
            else_args,
            ..
        } => {
            let mut out = into(then_target, then_args);
            out.extend(into(else_target, else_args));
            out
        }
        _ => Vec::new(),
    }
}

/// Every use of every value: the ops and terminators that name it.
fn uses_of(func: &Func) -> FxHashMap<ValueId, Vec<Use>> {
    let mut map: FxHashMap<ValueId, Vec<Use>> = FxHashMap::default();
    for block in &func.blocks {
        for &op in &block.ops {
            for operand in operands_of(&func.values[op.0 as usize].kind) {
                map.entry(operand).or_default().push(Use::Op(op));
            }
        }
        for operand in operands_of_terminator(&block.terminator) {
            map.entry(operand).or_default().push(Use::Terminator);
        }
    }
    map
}

/// Where a value is used: by an op, or by a block's terminator (a jump's
/// argument, a return), which this never counts as private.
#[derive(Clone, Copy)]
enum Use {
    Op(ValueId),
    Terminator,
}

/// `buffer` is an `ArrayBuffer` allocated in this function, used only to build
/// views of kind `k` and to ask its length or whether it is `null`.
fn private_buffer(
    func: &Func,
    readers: &FxHashMap<ValueId, Vec<Use>>,
    buffer: ValueId,
    k: super::builtin::ElementKind,
) -> bool {
    let allocated = matches!(
        &func.values[buffer.0 as usize].kind,
        OpKind::Call { callee: Callee::External(name), .. } if name == "nts_buffer_new"
    );
    allocated
        && readers.get(&buffer).into_iter().flatten().all(|used| match used {
            Use::Terminator => false,
            Use::Op(op) => match &func.values[op.0 as usize] {
                user if matches!(&user.kind, OpKind::Call { callee: Callee::External(name), args, .. }
                    if is_view_constructor(name) && args.first() == Some(&buffer)) =>
                {
                    kind(&user.ty) == Some(k)
                }
                user => match &user.kind {
                    OpKind::Call { callee: Callee::External(name), .. } => {
                        BUFFER_QUERIES.contains(&name.as_str())
                    }
                    OpKind::Binary { op, .. } => {
                        matches!(op, super::BinOp::Eq | super::BinOp::Ne)
                    }
                    _ => false,
                },
            },
        })
}
