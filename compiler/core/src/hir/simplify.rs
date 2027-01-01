//! Operations whose answer is one of their own operands.
//!
//! # Why this is a pass and not the C compiler's problem
//!
//! Mostly it *is* the C compiler's problem, and clang does remove an `| 0`.
//! This pass exists for what happens before clang sees anything: every one of
//! these operations is a value that reference counting has to place, that
//! liveness has to track, that escape analysis has to follow, and that the SSA
//! verifier has to check. An identity left in the HIR is not free just because
//! it is free in the emitted code.
//!
//! It also makes the dumps readable, which matters more than it sounds. `nts hir
//! --prepared` is how every one of these passes gets debugged, and a listing
//! where a third of the lines are `or %16, 0` hides the two lines that are
//! wrong.
//!
//! # What counts as an identity
//!
//! Only what is exact for every value of the type, which rules out most of the
//! obvious float rules. `x + 0.0` is not `x`: it turns `-0.0` into `+0.0`, and
//! `1 / -0` and `1 / 0` differ, so a fold that quietly loses the sign of zero
//! changes what a program prints. The integer rules have no such corner —
//! two's-complement addition of zero is addition of zero.
//!
//! `x | 0` is the interesting one, because in TypeScript it is not an identity
//! at all: it is `ToInt32(x)`, which is the whole point of writing it. It
//! becomes an identity only *after* specialization has proved `x` is already an
//! `i32` and turned the coercion into a plain bitwise or. So this pass runs
//! after specialization, and would be wrong before it.

use rustc_hash::FxHashMap;

use super::{BinOp, Callee, Func, HirType, Licence, ManagedType, Op, OpKind, ValueId};

/// Replace operations that return an operand unchanged, and report how many.
pub fn simplify(func: &mut Func) -> usize {
    let mut replacement: FxHashMap<ValueId, ValueId> = FxHashMap::default();

    for index in 0..func.values.len() {
        let id = ValueId(u32::try_from(index).unwrap_or(0));
        if let Some(same) = identity(func, id) {
            // Chains collapse as they are built, because a value is only ever
            // replaced by one defined before it: `%3 = %2` is already resolved
            // by the time `%4 = %3` is looked at.
            let target = replacement.get(&same).copied().unwrap_or(same);
            replacement.insert(id, target);
        }
    }
    let folded = fold_conversions(func)
        + forward_stores(func)
        + erased_tags(func)
        + one_unit_comparisons(func);
    if replacement.is_empty() {
        return folded;
    }

    let of = |value: ValueId| replacement.get(&value).copied().unwrap_or(value);
    for index in 0..func.values.len() {
        let mut kind = func.values[index].kind.clone();
        substitute(&mut kind, of);
        func.values[index].kind = kind;
    }
    for block in &mut func.blocks {
        substitute_terminator(&mut block.terminator, of);
    }

    // The replaced operations are now unread. Dead-code elimination is what
    // removes them, which is where removing things belongs.
    replacement.len() + folded
}

/// A one-unit string compared is a unit read compared.
///
/// `s[i] === "x"` made a one-character string of `s[i]` to compare it with
/// `"x"`: an allocation, a string comparison and a release per character, in
/// the loop `benchmarks/cases/str-index-read` is. `s.charCodeAt(i) === 120`
/// answers the same, and is one load. So `==`/`!=` with a one-unit literal on
/// one side and `s[i]` or `s.charAt(i)` on the other becomes the checked unit
/// read compared with that unit's code.
///
/// Exact, because of which index each takes:
///
/// - `charAt` takes its index the way `charCodeAt` does (`1.5` reads 1, `NaN`
///   reads 0), and out of range answers `""` where `charCodeAt` answers `NaN`;
///   neither equals the unit. So any index.
/// - `s[i]` is a property access, and only an integer finds a unit: `s[1.5]`
///   and `s[NaN]` are `undefined` where `charCodeAt` would read 1 and 0. So
///   only an index that reached `nts_str_at` from an integer. Out of range,
///   `s[i]` stops the program in nts and is `undefined` in JavaScript; the unit
///   read answers `NaN`, unequal, which is JavaScript's answer.
///
/// After specialization, which is what made the index an integer, and before
/// ownership, so the string the call would have made is never counted. The
/// call goes too where the comparison was its only reader: dead-code
/// elimination would keep it, for the stop it makes out of range.
fn one_unit_comparisons(func: &mut Func) -> usize {
    let mut rewritten = 0;
    for block in 0..func.blocks.len() {
        let mut at = 0;
        while at < func.blocks[block].ops.len() {
            let id = func.blocks[block].ops[at];
            let Some((string, index, code)) = one_unit_comparison(func, id) else {
                at += 1;
                continue;
            };
            let origin = func.values[id.0 as usize].origin.clone();
            let unit = ValueId(u32::try_from(func.values.len()).unwrap_or(u32::MAX));
            func.values.push(Op {
                kind: OpKind::StringUnitAt {
                    string,
                    index,
                    checked: true,
                },
                ty: HirType::NUMBER,
                origin: origin.clone(),
            });
            let constant = ValueId(u32::try_from(func.values.len()).unwrap_or(u32::MAX));
            func.values.push(Op {
                kind: OpKind::ConstFloat(f64::from(code)),
                ty: HirType::NUMBER,
                origin,
            });
            func.blocks[block].ops.splice(at..at, [unit, constant]);
            let read = match &func.values[id.0 as usize].kind {
                OpKind::Binary { lhs, rhs, .. } => {
                    if matches!(func.values[lhs.0 as usize].kind, OpKind::Call { .. }) {
                        *lhs
                    } else {
                        *rhs
                    }
                }
                _ => unreachable!("`one_unit_comparison` answers only for a binary operation"),
            };
            if let OpKind::Binary { lhs, rhs, .. } = &mut func.values[id.0 as usize].kind {
                *lhs = unit;
                *rhs = constant;
            }
            // The call stops the program on an index out of range, so dead-code
            // elimination keeps it even unread. Where the comparison was its
            // only reader, that stop is exactly what the unit read answers
            // `false` for instead, as JavaScript does, so it goes here.
            if !read_anywhere(func, read) {
                for (index, ops) in func.blocks.iter_mut().map(|b| &mut b.ops).enumerate() {
                    if let Some(position) = ops.iter().position(|op| *op == read) {
                        ops.remove(position);
                        if index == block && position < at {
                            at -= 1;
                        }
                        break;
                    }
                }
            }
            rewritten += 1;
            at += 3;
        }
    }
    rewritten
}

/// Whether any operation in a block, or any terminator, reads `value`.
fn read_anywhere(func: &Func, value: ValueId) -> bool {
    func.blocks.iter().any(|block| {
        block
            .ops
            .iter()
            .any(|op| super::operands_of(&func.values[op.0 as usize].kind).contains(&value))
            || super::operands_of_terminator(&block.terminator).contains(&value)
    })
}

/// The string, index and unit of a `==`/`!=` [`one_unit_comparisons`] reads
/// as a unit read.
fn one_unit_comparison(func: &Func, id: ValueId) -> Option<(ValueId, ValueId, u16)> {
    let OpKind::Binary {
        op: BinOp::Eq | BinOp::Ne,
        lhs,
        rhs,
    } = func.values[id.0 as usize].kind
    else {
        return None;
    };
    let unit = |value: ValueId| match &func.values[value.0 as usize].kind {
        OpKind::ConstString(text) => {
            let mut units = text.encode_utf16();
            match (units.next(), units.next()) {
                (Some(unit), None) => Some(unit),
                _ => None,
            }
        }
        _ => None,
    };
    let (read, code) = match (unit(lhs), unit(rhs)) {
        (None, Some(code)) => (lhs, code),
        (Some(code), None) => (rhs, code),
        _ => return None,
    };
    let OpKind::Call {
        callee: Callee::External(helper),
        args,
        ..
    } = &func.values[read.0 as usize].kind
    else {
        return None;
    };
    let [string, index] = args.as_slice() else {
        return None;
    };
    let index = match helper.as_str() {
        "nts_str_char_at" => integer_behind(func, *index).unwrap_or(*index),
        "nts_str_at" => integer_behind(func, *index)?,
        _ => return None,
    };
    Some((*string, index, code))
}

/// The integer a `double` index was converted from, or the index itself where
/// it is one already.
fn integer_behind(func: &Func, index: ValueId) -> Option<ValueId> {
    let op = &func.values[index.0 as usize];
    if matches!(op.ty, HirType::Int { .. }) {
        return Some(index);
    }
    match op.kind {
        OpKind::Convert(from) if matches!(func.values[from.0 as usize].ty, HirType::Int { .. }) => {
            Some(from)
        }
        _ => None,
    }
}

/// Collapse a conversion of a conversion, where the detour was exact.
///
/// The lowering converts to `number` because that is the expression's type, and
/// specialization converts back because that is what the arithmetic wants.
/// Neither can see the other, so a byte out of a `Uint8Array` reaches an `i32`
/// add as `u8 -> f64 -> i32`: `uitofp i8 ... to double` and `fptosi double ...
/// to i32` around a value that was already an integer.
///
/// `benchmarks/cases/bytes` says in its own comment that "the byte that comes out
/// of it is already an integer, so the arithmetic after it stays integer
/// without anything having to prove it". It did not.
///
/// Sound only when the detour loses nothing *and* the destination could have
/// held the source directly. An `f64` represents every integer up to 32 bits
/// exactly, so the first is a width test; the second stops this turning an
/// out-of-range `fptoui` -- which is poison -- into a defined truncation, which
/// would be a different program even if a better-behaved one.
fn fold_conversions(func: &mut Func) -> usize {
    let mut folded = 0;
    for index in 0..func.values.len() {
        let OpKind::Convert(middle) = func.values[index].kind else {
            continue;
        };
        let OpKind::Convert(source) = func.values[middle.0 as usize].kind else {
            continue;
        };
        let detour = &func.values[middle.0 as usize].ty;
        let from = &func.values[source.0 as usize].ty;
        let to = &func.values[index].ty;
        if exact_through(from, detour) && fits(from, to) {
            func.values[index].kind = OpKind::Convert(source);
            folded += 1;
        }
    }
    folded
}

/// Whether an erased value read back at `ty` is always the value erased.
fn erasure_round_trips(ty: &HirType) -> bool {
    match ty {
        HirType::BigInt | HirType::Bool | HirType::Float { bits: 64 } | HirType::Managed(_) => true,
        HirType::Int { bits, .. } => *bits <= 32,
        _ => false,
    }
}

/// The tag of an erased number or boolean, which its type already decides.
///
/// `typeof value === "number"` on a value erased from a `double` was a tag
/// read the backend had to perform: the Wasm lane's `eraseNumbers` kernel kept
/// one per iteration once nothing stood between the erasure and its read. A
/// reference's tag is not decided by its type -- a null pointer is `null` or
/// `undefined` by the erasure's `absent` -- so only scalars fold.
///
/// And an erased 32-bit integer read back as a `double` is that integer
/// widened: the erasure converted it to the double it reads back as.
///
/// And the absence read back as a reference is the null reference, which is
/// what every backend makes of it -- C reads a zero payload, Wasm answers a
/// nullish value with `ref.null`, and an optional chain is lowered as that
/// read compared with null. Scalarize leaves exactly this behind: an optional
/// field the constructor never writes is its zero, `undefined`, and
/// `s.nested?.ref` then unerased a constant to a class nothing builds
/// (`tests/programs/optional-unassigned`, the integrity step's
/// `unerase-is-built`). Folded, the comparison with null is decided and the
/// read behind it goes.
fn erased_tags(func: &mut Func) -> usize {
    let mut folded = 0;
    for index in 0..func.values.len() {
        if let OpKind::Unerase { value, .. } = func.values[index].kind
            && matches!(
                func.values[value.0 as usize].kind,
                OpKind::ConstNull | OpKind::ConstUndefined
            )
            && matches!(func.values[index].ty, HirType::Managed(_))
        {
            func.values[index].kind = OpKind::ConstNull;
            folded += 1;
            continue;
        }
        if let OpKind::Unerase { value, .. } = func.values[index].kind
            && let OpKind::Erase { value: source, .. } = func.values[value.0 as usize].kind
            && matches!(func.values[source.0 as usize].ty, HirType::Int { bits, .. } if bits <= 32)
            && func.values[index].ty == (HirType::Float { bits: 64 })
        {
            func.values[index].kind = OpKind::Convert(source);
            folded += 1;
            continue;
        }
        if let OpKind::Call {
            callee: Callee::External(helper),
            args,
            ..
        } = &func.values[index].kind
            && helper == "nts_value_to_number"
            && let [erased] = args.as_slice()
            && let OpKind::Erase { value, .. } = func.value(*erased).kind
            && func.value(value).ty == HirType::NUMBER
            && !super::claims::is_claim(&func.value(value).kind)
        {
            func.values[index].kind = OpKind::Convert(value);
            folded += 1;
            continue;
        }
        let OpKind::TagOf { value } = func.values[index].kind else {
            continue;
        };
        let OpKind::Erase { value: source, .. } = func.values[value.0 as usize].kind else {
            continue;
        };
        // A collection claim's type is not yet its payload's: until the
        // contents proof resolves it, its tag is the read's (`hir::claims`).
        if super::claims::is_claim(&func.values[source.0 as usize].kind) {
            continue;
        }
        let tag = match func.values[source.0 as usize].ty {
            HirType::Float { .. } | HirType::Int { .. } => super::tags::NUMBER,
            HirType::Bool => super::tags::BOOLEAN,
            _ => continue,
        };
        func.values[index].kind = OpKind::ConstInt(i128::from(tag));
        folded += 1;
    }
    folded
}

/// Whether every value of `from` survives a trip through `detour` unchanged.
fn exact_through(from: &HirType, detour: &HirType) -> bool {
    matches!(detour, HirType::Float { bits: 64 })
        && matches!(from, HirType::Int { bits, .. } if *bits <= 32)
}

/// Whether every value of `from` is a value of `to`, so the direct conversion
/// is the same operation the detour performed.
fn fits(from: &HirType, to: &HirType) -> bool {
    let (
        HirType::Int {
            bits: narrow,
            signed: from_signed,
        },
        HirType::Int {
            bits: wide,
            signed: to_signed,
        },
    ) = (from, to)
    else {
        return false;
    };
    if from_signed == to_signed {
        narrow <= wide
    } else if *to_signed {
        // An unsigned source needs a bit for the sign it does not have.
        narrow < wide
    } else {
        false
    }
}

/// The operand an operation returns unchanged, if it returns one.
fn identity(func: &Func, value: ValueId) -> Option<ValueId> {
    let op = &func.values[value.0 as usize];
    match &op.kind {
        // A conversion to the type it already has. Specialization inserts these
        // where it does not yet know whether a coercion is needed, and finding
        // out is this pass's job rather than the emitter's.
        OpKind::Convert(operand) if func.values[operand.0 as usize].ty == op.ty => Some(*operand),
        // An erasure read straight back at the type it erased, where the trip
        // preserves every value. A BigInt keeps every bit; a double, a boolean,
        // a reference and a 32-bit integer survive the double an erased number
        // is. A wider native integer does not -- it can round -- so it stays.
        // So does a read whose slots are checked: an array's type is what it
        // doubts, unless the array is made here or has passed that very check. An
        // array of values stays one; what an array of references holds is asked
        // of an element, which may come later.
        OpKind::Unerase { value, licence, .. } => {
            let OpKind::Erase { value: source, .. } = func.value(*value).kind else {
                return None;
            };
            let known = match func.value(source).kind {
                OpKind::ArrayNew { .. } => true,
                OpKind::Unerase { licence, .. } => licence == Licence::Slots && of_values(&op.ty),
                _ => false,
            };
            let checks = matches!(
                licence,
                Licence::Slots
                    | Licence::FamilySlots
                    | Licence::Fills
                    | Licence::Copies
                    | Licence::Class
            );
            if checks && !known {
                return None;
            }
            (func.value(source).ty == op.ty && erasure_round_trips(&op.ty)).then_some(source)
        }
        OpKind::Binary { op: bin, lhs, rhs } => {
            let integral = matches!(op.ty, HirType::Int { .. });
            if !integral {
                // Every rule below has a floating-point counterexample, and the
                // counterexample is always the sign of zero.
                return None;
            }
            let left = constant(func, *lhs);
            let right = constant(func, *rhs);
            match bin {
                // Commutative, so either side may be the unit.
                BinOp::Add | BinOp::BitOr | BinOp::BitXor => match (left, right) {
                    (_, Some(0)) => Some(*lhs),
                    (Some(0), _) => Some(*rhs),
                    _ => None,
                },
                BinOp::Mul => match (left, right) {
                    (_, Some(1)) => Some(*lhs),
                    (Some(1), _) => Some(*rhs),
                    _ => None,
                },
                // Not commutative: `0 - x` is not `x`, and neither is `0 >> x`.
                BinOp::Sub | BinOp::Shl | BinOp::Shr | BinOp::UShr => {
                    (right == Some(0)).then_some(*lhs)
                }
                _ => None,
            }
        }
        _ => None,
    }
}

/// Whether `ty` is an array whose slots are tagged values.
fn of_values(ty: &HirType) -> bool {
    matches!(ty, HirType::Managed(ManagedType::Array(element)) if **element == HirType::Erased)
}

/// A value's integer constant, if it is one.
fn constant(func: &Func, value: ValueId) -> Option<i128> {
    match func.values[value.0 as usize].kind {
        OpKind::ConstInt(literal) => Some(literal),
        _ => None,
    }
}

/// Rewrite every value an operation reads.
///
/// Exhaustive by construction: a new variant with an operand will not compile
/// until it is listed, which is the only way a substitution stays correct as the
/// instruction set grows.
/// An `await`'s rejection edge, whose arguments are operands like any other.
///
/// They are the values the handler's parameters receive, and a renumbering that
/// missed them would hand a handler a value that no longer exists.
fn substitute_rejection(rejection: Option<&mut super::Rejection>, of: impl Fn(ValueId) -> ValueId) {
    if let Some(rejection) = rejection {
        for arg in &mut rejection.args {
            *arg = of(*arg);
        }
    }
}

// Kept whole, as the C backend's own dispatch is and for the same reason: this
// is the one place that says which values every operation reads, and an arm
// split out of it is an operand list a renumbering can miss. Being exhaustive
// over `OpKind` is what makes a new operation fail to compile here rather than
// silently keep a stale `ValueId`.
#[allow(clippy::too_many_lines)]
pub fn substitute(kind: &mut OpKind, of: impl Fn(ValueId) -> ValueId) {
    match kind {
        OpKind::Validation(witness) => witness.check.remap(of),
        OpKind::Optional { defined, payload } => {
            *defined = of(*defined);
            *payload = of(*payload);
        }
        OpKind::NativeBridge { closure, .. } => *closure = of(*closure),

        OpKind::Erase { value, .. }
        | OpKind::TagOf { value }
        | OpKind::Unerase { value, .. }
        | OpKind::InstanceOf { value, .. }
        | OpKind::ViewOfClass { view: value, .. }
        | OpKind::SharedFieldGet { value, .. }
        | OpKind::OpenFieldGet { object: value, .. } => {
            *value = of(*value);
        }
        // Two operands and nothing else, whatever they are called.
        OpKind::NativeCopy {
            destination: first,
            source: second,
        }
        | OpKind::OpenFieldSet {
            object: first,
            value: second,
            ..
        }
        | OpKind::PromiseSubscribe {
            promise: first,
            reaction: second,
            ..
        }
        | OpKind::NativeBlock {
            invoke: first,
            context: second,
            ..
        } => {
            *first = of(*first);
            *second = of(*second);
        }
        OpKind::Suspend { promise, frame, .. } => {
            if let Some(promise) = promise {
                *promise = of(*promise);
            }
            *frame = of(*frame);
        }
        OpKind::Await {
            promise,
            rejects_to,
        } => {
            *promise = of(*promise);
            substitute_rejection(rejects_to.as_mut(), of);
        }
        OpKind::CellReady { cell, .. } => *cell = of(*cell),

        OpKind::Param(_)
        | OpKind::BlockParam(_)
        | OpKind::ConstInt(_)
        | OpKind::ConstHandle(_)
        | OpKind::ConstFloat(_)
        | OpKind::DispatchSlot(_)
        | OpKind::OwnFrame
        | OpKind::ConstBool(_)
        | OpKind::ConstString(_)
        | OpKind::RegExpMatcher(_)
        | OpKind::Provided(_)
        | OpKind::ConstTemplate { .. }
        | OpKind::ConstNull
        | OpKind::RefusedString
        | OpKind::ConstUndefined
        | OpKind::ClosureStatic
        | OpKind::ObjectNew { region: None, .. }
        | OpKind::GlobalGet(_)
        | OpKind::NativeLocal { .. }
        | OpKind::NativeSizeOf(_)
        | OpKind::ObjcClass { .. }
        | OpKind::ObjcSelector { .. }
        | OpKind::DelegateInvoke { .. } => {}
        OpKind::OptionalDefined(value)
        | OpKind::OptionalPayload(value)
        | OpKind::GlobalSet { value, .. } => *value = of(*value),
        OpKind::KeyIndex { key, .. } => *key = of(*key),
        OpKind::StringUnitAt { string, index, .. } => {
            *string = of(*string);
            *index = of(*index);
        }
        OpKind::Binary { lhs, rhs, .. } => {
            *lhs = of(*lhs);
            *rhs = of(*rhs);
        }
        OpKind::Unary { operand, .. }
        | OpKind::Convert(operand)
        | OpKind::StringFragment { input: operand, .. }
        | OpKind::NativeStringView { string: operand }
        | OpKind::FieldView { value: operand, .. } => *operand = of(*operand),
        OpKind::Call { args, .. } | OpKind::ConcatParts(args) => {
            for arg in args {
                *arg = of(*arg);
            }
        }
        OpKind::Yield { value } | OpKind::Return(value) => {
            if let Some(value) = value {
                *value = of(*value);
            }
        }
        OpKind::Retain(object) | OpKind::Release(object) | OpKind::Length(object) => {
            *object = of(*object);
        }
        OpKind::ObjectNew {
            region: Some(region),
            ..
        } => *region = of(*region),
        OpKind::ArrayNew { length, region, .. } => {
            *length = of(*length);
            if let Some(region) = region {
                *region = of(*region);
            }
        }
        OpKind::FieldGet { object, .. } => *object = of(*object),
        OpKind::FieldSet { object, value, .. } => {
            *object = of(*object);
            *value = of(*value);
        }
        OpKind::NativeMalloc { bytes } => *bytes = of(*bytes),
        OpKind::NativeFieldAddress { pointer, .. }
        | OpKind::NativeBitLoad { pointer, .. }
        | OpKind::NativeFree { pointer }
        | OpKind::NativePointerBits { pointer } => *pointer = of(*pointer),
        OpKind::NativeIndexAddress {
            pointer: array,
            index,
        }
        | OpKind::NativeLoad {
            pointer: array,
            index,
        }
        | OpKind::ArrayGet { array, index, .. }
        | OpKind::RecordSlot { array, index, .. }
        | OpKind::IndexPresent { array, index } => {
            *array = of(*array);
            *index = of(*index);
        }
        OpKind::RecordField {
            array,
            slot,
            stored,
            ..
        } => {
            *array = of(*array);
            *slot = of(*slot);
            if let Some(value) = stored {
                *value = of(*value);
            }
        }
        OpKind::NativeBitStore { pointer, value, .. } => {
            *pointer = of(*pointer);
            *value = of(*value);
        }
        OpKind::NativeStore {
            pointer: array,
            index,
            value,
        }
        | OpKind::ArraySet {
            array,
            index,
            value,
            ..
        } => {
            *array = of(*array);
            *index = of(*index);
            *value = of(*value);
        }
    }
}

/// Rewrite every value a terminator reads, including the arguments it carries.
pub fn substitute_terminator(terminator: &mut super::Terminator, of: impl Fn(ValueId) -> ValueId) {
    match terminator {
        super::Terminator::Return(Some(value)) => *value = of(*value),
        super::Terminator::Return(None)
        | super::Terminator::Unreachable
        | super::Terminator::FellThrough => {}
        super::Terminator::Jump { args, .. } => {
            for arg in args {
                *arg = of(*arg);
            }
        }
        super::Terminator::Branch {
            cond,
            then_args,
            else_args,
            ..
        } => {
            *cond = of(*cond);
            for arg in then_args.iter_mut().chain(else_args.iter_mut()) {
                *arg = of(*arg);
            }
        }
    }
}

/// A field read whose answer was just written, replaced by what was written.
///
/// ```text
///   field.set %1.3 = %7
///   %9 = field.get %1.3     ->   %9 is %7
/// ```
///
/// # Why this is worth a pass when clang would do it
///
/// Because two of the three backends are not clang, and the one that is does
/// not see this shape. The JVM lane found it in `benchmarks/common/awfy-som.ts`,
/// which is the same source as `som/Random.java` and compiles to more dex:
///
/// ```text
///   ours  15 units                    reference  13 units
///     iput v0, Random.seed:I            iput v0, Random.seed:I
///     iget v2, v2, Random.seed:I        return v0
///     return v2
/// ```
///
/// `this.seed = …; return this.seed;` goes back to memory for a value computed
/// two instructions earlier, where javac kept it in a register. Two units, and
/// **it is not a benchmark row** -- that lane counted the pattern across the
/// whole program and found two sites. It is here because a load that has to
/// exist is a value liveness tracks, escape analysis follows and reference
/// counting places, which is this module's own argument for existing.
///
/// # What invalidates a record, and why the list is a whitelist
///
/// Two SSA values can name one object, so a store to field *n* of anything
/// drops every record for field *n* -- the pair is keyed by value and the
/// invalidation is keyed by field, deliberately, because it is the aliasing
/// that is unknown rather than the field.
///
/// Everything that is not provably incapable of writing a field clears the
/// whole map: a call can write anything, and so can whatever a `Release` frees.
/// Stated as a whitelist so that a variant added later invalidates by default
/// rather than being silently assumed pure -- the failure of the other
/// direction is a wrong answer that runs.
///
/// Within one block only. A dominating store in another block is the same fact
/// and needs the dominator tree to establish that nothing between them wrote;
/// the single-block form is what the two known sites are.
///
/// Runs **before** `rc::insert`, which is what makes it safe under reference
/// counting: the counts are placed on the program this leaves behind rather
/// than on the loads it removed.
pub(super) fn forward_stores(func: &mut Func) -> usize {
    let mut replacement: FxHashMap<ValueId, ValueId> = FxHashMap::default();
    for block in &func.blocks {
        let mut stored: FxHashMap<(ValueId, u32), ValueId> = FxHashMap::default();
        for op in &block.ops {
            match &func.values[op.0 as usize].kind {
                OpKind::FieldSet {
                    object,
                    field,
                    value,
                } => {
                    let (object, field, value) = (*object, *field, *value);
                    stored.retain(|(_, at), _| *at != field);
                    stored.insert((object, field), value);
                }
                OpKind::FieldGet { object, field } => {
                    let Some(value) = stored.get(&(*object, *field)).copied() else {
                        continue;
                    };
                    // **The store and the load must agree on machine type**, and
                    // often they do not. This pass runs after specialization,
                    // which narrows a *load* to the field's specialized type
                    // while the stored value can still be the `f64` a literal
                    // was lowered as: `field.set %1.0 = <f64 5>` followed by
                    // `%11 = field.get %1.0 : i32` is the common shape, and it
                    // is declined. Forwarding across it would hand the reader a
                    // double where an integer was wanted.
                    //
                    // Measured rather than assumed -- it is why
                    // `tests/programs/a-field-read-after-its-own-write` has arms that
                    // keep their load for a reason other than aliasing, and
                    // that example says which. Inserting the conversion instead
                    // is a larger change with a smaller motivating case.
                    // **Scalars only, and a managed reference is the case this
                    // exists to stay out of.** A load of a reference is not
                    // merely a load: `tests/memory/subclass-field` says
                    // in its own comment that the read of `b.left` *takes* --
                    // the slot is overwritten before anything else reaches it,
                    // so the reference moves out rather than being copied and
                    // the overwriting store owes nothing.
                    //
                    // Forwarding it is **correct and costs allocations**. `got`
                    // becomes a second live reference at the moment of the
                    // overwrite, so the store now owes a release and the object
                    // can no longer live in the frame: that case went from 0
                    // allocations to 17, having agreed with node throughout.
                    // The answer never moved, which is why the `memory` step is
                    // what caught it and no differential could have.
                    //
                    // The motivating site is `seed: number`. Ownership belongs
                    // to `own.rs` and `rc`, and a redundant-load rule has no
                    // business reasoning about it.
                    //
                    // **Except where there is no ownership to duplicate.** The
                    // argument above is entirely about a count: the load takes,
                    // so forwarding makes a second live reference and the store
                    // then owes a release. A value with no count has none of
                    // that, and `own.rs::counted_here` already says which
                    // values those are -- it answers `false` for a string
                    // literal, a null and an undefined, because they are static
                    // data the runtime treats as immortal.
                    //
                    // So the three of them forward, and this is not a second
                    // list deciding the same question: it is a strict subset of
                    // one `own.rs` states, chosen because those three are also
                    // the ones whose *placement* cannot move. `counted_here`
                    // answers `false` for two more -- `ClosureStatic` and a
                    // frame-placed `Call` -- and they are deliberately left
                    // out. A frame-placed result is frame-placed *because*
                    // `place_allocations` proved it does not outlive the frame,
                    // and extending its live range is the kind of reasoning
                    // that pass owns, not this one. That is the same sentence
                    // as the paragraph above, one pass over.
                    //
                    // The shape that prompted it is a `throw`: a provided
                    // error is built with `field.set %o.0 = <const "...">` and
                    // read straight back out by `field.get %o.0` to hand
                    // `nts_uncaught` the message, because the runtime cannot
                    // read a `message` field and the compiler can.
                    //
                    // **109 sites, not the 717 that `throw new X(...)`**, and
                    // the difference is this pass working rather than missing
                    // them. A user-defined error class stores its message
                    // inside its own constructor, so a `call` sits between the
                    // store and the load and clears the map -- correctly, since
                    // a call can write any field. 608 of the corpus's throws
                    // are that shape, 263 of them `ERR_INVALID_ARG_TYPE`. The
                    // first number this comment carried was 717, which is the
                    // count of the *source construct* and not of the pattern.
                    let stored_is_immortal = matches!(
                        func.values[value.0 as usize].kind,
                        OpKind::ConstString(_)
                            | OpKind::ConstNull
                            | OpKind::RefusedString
                            | OpKind::ConstUndefined
                    );
                    let owned_reference =
                        matches!(func.values[op.0 as usize].ty, HirType::Managed(_))
                            && !stored_is_immortal;
                    if !owned_reference
                        && func.values[op.0 as usize].ty == func.values[value.0 as usize].ty
                    {
                        let target = replacement.get(&value).copied().unwrap_or(value);
                        replacement.insert(*op, target);
                    }
                }
                kind if leaves_fields_alone(kind) => {}
                _ => stored.clear(),
            }
        }
    }
    if replacement.is_empty() {
        return 0;
    }
    let of = |value: ValueId| replacement.get(&value).copied().unwrap_or(value);
    for index in 0..func.values.len() {
        let mut kind = func.values[index].kind.clone();
        substitute(&mut kind, of);
        func.values[index].kind = kind;
    }
    for block in &mut func.blocks {
        substitute_terminator(&mut block.terminator, of);
    }
    replacement.len()
}

/// Whether an operation is incapable of writing any object field.
///
/// A whitelist, and the default is "it can". See [`forward_stores`].
const fn leaves_fields_alone(kind: &OpKind) -> bool {
    matches!(
        kind,
        OpKind::Param(_)
            | OpKind::BlockParam(_)
            | OpKind::ConstInt(_)
            | OpKind::ConstFloat(_)
            | OpKind::DispatchSlot(_)
            | OpKind::OwnFrame
            | OpKind::ConstBool(_)
            | OpKind::ConstString(_)
            | OpKind::RegExpMatcher(_)
            | OpKind::ConstTemplate { .. }
            | OpKind::ConstNull
            | OpKind::RefusedString
            | OpKind::ConstUndefined
            | OpKind::Binary { .. }
            | OpKind::Unary { .. }
            | OpKind::Convert(_)
            | OpKind::NativePointerBits { .. }
            | OpKind::NativeStringView { .. }
            | OpKind::FieldView { .. }
            | OpKind::TagOf { .. }
            | OpKind::InstanceOf { .. }
            | OpKind::Length(_)
            | OpKind::Erase { .. }
            | OpKind::Unerase { .. }
            | OpKind::FieldGet { .. }
            | OpKind::SharedFieldGet { .. }
            | OpKind::OpenFieldGet { .. }
            | OpKind::ArrayGet { .. }
            | OpKind::StringUnitAt { .. }
            | OpKind::KeyIndex { .. }
            | OpKind::GlobalGet(_)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hir::{Block, Op, Param, Terminator};
    use nts_diagnostics::{Location, SourceId, Span};
    use nts_semantic_schema::Origin;

    fn origin() -> Origin {
        Origin::source(Location {
            file: SourceId(0),
            span: Span::new(0, 1),
        })
    }

    fn i32_ty() -> HirType {
        HirType::Int {
            bits: 32,
            signed: true,
        }
    }

    fn op(kind: OpKind, ty: HirType) -> Op {
        Op {
            kind,
            ty,
            origin: origin(),
        }
    }

    fn one_block(values: Vec<Op>, ops: Vec<ValueId>, returns: ValueId) -> Func {
        Func {
            name: "f".to_owned(),
            params: vec![Param {
                name: "a".to_owned(),
                ty: i32_ty(),
                origin: origin(),
                known: crate::hir::facts::Facts::TOP,
                written: None,
                shape: crate::hir::ParamShape::Ordinary,
            }],
            return_type: i32_ty(),
            values,
            blocks: vec![Block {
                params: Vec::new(),
                ops,
                terminator: Terminator::Return(Some(returns)),
            }],
            origin: origin(),
            exported: true,
            raises: false,
            initializes_receiver: false,
            async_result: None,
            frame: None,
            abstract_declaration: false,
            obligations: Vec::new(),
            exact: rustc_hash::FxHashMap::default(),
            written_return: None,
            result_absent: crate::hir::Absent::Impossible,
            validation: None,
            written_return_elements: Vec::new(),
        }
    }

    /// `(a | 0) + 0` is `a`, twice over, and the chain has to collapse in one
    /// pass or the second identity is left pointing at the first.
    #[test]
    fn a_chain_of_identities_collapses_to_its_source() {
        let mut func = one_block(
            vec![
                op(OpKind::Param(0), i32_ty()),
                op(OpKind::ConstInt(0), i32_ty()),
                op(
                    OpKind::Binary {
                        op: BinOp::BitOr,
                        lhs: ValueId(0),
                        rhs: ValueId(1),
                    },
                    i32_ty(),
                ),
                op(
                    OpKind::Binary {
                        op: BinOp::Add,
                        lhs: ValueId(2),
                        rhs: ValueId(1),
                    },
                    i32_ty(),
                ),
            ],
            vec![ValueId(0), ValueId(1), ValueId(2), ValueId(3)],
            ValueId(3),
        );

        assert_eq!(simplify(&mut func), 2);
        assert_eq!(
            func.blocks[0].terminator,
            Terminator::Return(Some(ValueId(0))),
            "the return should read the parameter, not either identity",
        );
    }

    /// The sign of zero is why none of these rules apply to floats. `-0.0 + 0.0`
    /// is `+0.0`, and `1 / -0` is not `1 / 0`.
    #[test]
    fn adding_zero_to_a_float_is_not_the_identity() {
        let float = HirType::Float { bits: 64 };
        let mut func = one_block(
            vec![
                op(OpKind::Param(0), float.clone()),
                op(OpKind::ConstFloat(0.0), float.clone()),
                op(
                    OpKind::Binary {
                        op: BinOp::Add,
                        lhs: ValueId(0),
                        rhs: ValueId(1),
                    },
                    float,
                ),
            ],
            vec![ValueId(0), ValueId(1), ValueId(2)],
            ValueId(2),
        );
        assert_eq!(simplify(&mut func), 0);
    }

    /// `0 - x` is not `x`, and a rule written for the commutative operators
    /// would say it was.
    #[test]
    fn subtraction_only_cancels_on_the_right() {
        let mut func = one_block(
            vec![
                op(OpKind::Param(0), i32_ty()),
                op(OpKind::ConstInt(0), i32_ty()),
                op(
                    OpKind::Binary {
                        op: BinOp::Sub,
                        lhs: ValueId(1),
                        rhs: ValueId(0),
                    },
                    i32_ty(),
                ),
            ],
            vec![ValueId(0), ValueId(1), ValueId(2)],
            ValueId(2),
        );
        assert_eq!(simplify(&mut func), 0);
    }

    /// A conversion to the type the value already has.
    #[test]
    fn converting_to_the_type_it_already_has_is_nothing() {
        let mut func = one_block(
            vec![
                op(OpKind::Param(0), i32_ty()),
                op(OpKind::Convert(ValueId(0)), i32_ty()),
            ],
            vec![ValueId(0), ValueId(1)],
            ValueId(1),
        );
        assert_eq!(simplify(&mut func), 1);
        assert_eq!(
            func.blocks[0].terminator,
            Terminator::Return(Some(ValueId(0)))
        );
    }
}
