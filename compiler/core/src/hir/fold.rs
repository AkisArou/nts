//! Replacing computations whose answer is already known.
//!
//! # Why the analysis should do this rather than the C compiler
//!
//! Because it knows things the C compiler cannot. `ToInt32(0.0)` is the
//! coercion half of `x | 0`, and it lowers to a call that reduces modulo 2^32
//! with `fmod` — total, correct, and expensive. Clang will not fold it away,
//! because from clang's side it is an opaque function of a runtime value.
//!
//! The analysis already proved the answer is exactly `0`. Saying so turns a
//! library call in a loop body into a constant.

use super::facts::Facts;
use super::flow::Analysis;
use super::{BinOp, BlockId, Callee, Func, HirType, OpKind, ValueId, simplify};
use rustc_hash::FxHashMap;

/// Replace pure operations of known result with constants, and report how many.
pub fn fold(func: &mut Func, analysis: &Analysis) -> usize {
    let hole_reads = super::holes::read_observations(func);
    let mut folded = 0;
    for index in 0..func.values.len() {
        let id = ValueId(u32::try_from(index).unwrap_or(0));

        // A parameter is an input and a call may have effects; neither is a
        // computation whose result can simply be written down. Constants are
        // already what they would be folded to.
        if matches!(
            func.values[index].kind,
            OpKind::Param(_)
                | OpKind::BlockParam(_)
                | OpKind::Call { .. }
                | OpKind::ConstInt(_)
                | OpKind::ConstHandle(_)
                | OpKind::ConstFloat(_)
                | OpKind::DispatchSlot(_)
                | OpKind::OwnFrame
                | OpKind::ConstBool(_)
                | OpKind::ConstString(_)
                | OpKind::Return(_)
        ) {
            continue;
        }
        // Bounds and initialization are separate obligations. A read that
        // may stop is its value only after the corresponding check returns.
        if super::may_stop(&func.values[index]) || hole_reads.contains(&id) {
            continue;
        }
        if let Some(answer) = numeric_comparison(func, analysis, id) {
            func.values[index].kind = OpKind::ConstBool(answer);
            folded += 1;
            continue;
        }
        // Two string constants joined are a string constant. Values come in
        // definition order, so a chain folds from its first link outward.
        if let OpKind::Binary {
            op: BinOp::Concat,
            lhs,
            rhs,
        } = func.values[index].kind
            && let Some(joined) = joined_constant(func, lhs, rhs)
        {
            func.values[index].kind = OpKind::ConstString(joined);
            folded += 1;
            continue;
        }

        // The position of a constant key, which decides the branches made from it.
        if let OpKind::KeyIndex { key, names } = &func.values[index].kind
            && let OpKind::ConstString(text) = &func.values[key.0 as usize].kind
        {
            func.values[index].kind = OpKind::ConstInt(names.position(text));
            folded += 1;
            continue;
        }

        let facts = analysis.get(id);
        if !exactly_one_value(facts) {
            continue;
        }
        // The constant takes the value's own type. An integer -- a C integer's
        // argument after `ToInt32` and its `Convert` -- is an integer constant;
        // a float constant typed `i32` is something C converts silently and
        // LLVM rejects (`'%v12' defined with type 'double' but expected 'i32'`).
        // Anything that is not a number keeps its operation.
        func.values[index].kind = match func.values[index].ty {
            HirType::Float { .. } => OpKind::ConstFloat(facts.lo),
            #[allow(clippy::cast_possible_truncation)]
            HirType::Int { .. } if facts.lo.fract() == 0.0 => OpKind::ConstInt(facts.lo as i128),
            _ => continue,
        };
        folded += 1;
    }
    folded
}

/// Drop a `ToIndex` of a number already proved to be an index, and report how
/// many.
///
/// `ToIndex` of a whole number at or above zero is that number, and the
/// lowering has refused what is negative or too large before it converts. So
/// the conversion of a proven whole number is no work -- and it is worse than
/// unread work, because it hides that a length and a bound are one value:
///
/// ```ts
/// const v = new Uint8Array(n);
/// for (let i = 0; i < n; i++) v[i] = i;
/// ```
///
/// `i < n` proves the store in range only while the length *is* `n`.
///
/// The operand is asked where the call is, past the guard that refused what is
/// below zero. A number that may be `-0` keeps its call: the call answers `+0`.
pub fn whole_indices(func: &mut Func, analysis: &Analysis) -> usize {
    let mut whole: FxHashMap<ValueId, ValueId> = FxHashMap::default();
    for (index, block) in func.blocks.iter().enumerate() {
        let here = BlockId(u32::try_from(index).unwrap_or(0));
        for &id in &block.ops {
            let OpKind::Call {
                callee: Callee::External(name),
                args,
                ..
            } = &func.value(id).kind
            else {
                continue;
            };
            let [operand] = args.as_slice() else {
                continue;
            };
            let facts = analysis.get_at(here, *operand);
            if name == "nts_to_index"
                && func.value(*operand).ty == func.value(id).ty
                && facts.integral()
                && !facts.maybe_nan
                && !facts.maybe_negative_zero
                && facts.lo >= 0.0
            {
                whole.insert(id, *operand);
            }
        }
    }
    if whole.is_empty() {
        return 0;
    }
    // An index of an index is two calls, so an answer is followed to its end.
    let of = |mut value: ValueId| {
        while let Some(&operand) = whole.get(&value) {
            value = operand;
        }
        value
    };
    for value in &mut func.values {
        simplify::substitute(&mut value.kind, of);
    }
    for block in &mut func.blocks {
        block.ops.retain(|id| !whole.contains_key(id));
        simplify::substitute_terminator(&mut block.terminator, of);
    }
    whole.len()
}

/// Machine numeric comparisons of proven singleton values. String facts can
/// describe lengths, so a singleton fact alone never licenses this fold.
fn numeric_comparison(func: &Func, analysis: &Analysis, id: ValueId) -> Option<bool> {
    let OpKind::Binary { op, lhs, rhs } = func.value(id).kind else {
        return None;
    };
    let numeric = |id| {
        matches!(
            func.value(id).ty,
            HirType::Int { .. } | HirType::Float { .. }
        )
    };
    if !numeric(lhs) || !numeric(rhs) {
        return None;
    }
    let (left, right) = (analysis.get(lhs), analysis.get(rhs));
    if !left.is_singleton() || !right.is_singleton() || left.maybe_nan || right.maybe_nan {
        return None;
    }
    match op {
        BinOp::Lt => Some(left.lo < right.lo),
        BinOp::Le => Some(left.lo <= right.lo),
        BinOp::Gt => Some(left.lo > right.lo),
        BinOp::Ge => Some(left.lo >= right.lo),
        _ => None,
    }
}

/// The longest string constant a fold will write.
///
/// A source of n lines can spell a string of 2^n units -- `const b = a + a;`,
/// `const c = b + b;`, and on -- and the compiler is not where that string should
/// be built. Past this the concatenation stays the program's, at run time, which
/// is where it was.
const JOINED_MAX: usize = 1 << 16;

/// Concatenation joins UTF-16 units, including a high/low pair at the join.
fn joined_constant(func: &Func, lhs: ValueId, rhs: ValueId) -> Option<super::JsText> {
    let (OpKind::ConstString(left), OpKind::ConstString(right)) = (
        &func.values[lhs.0 as usize].kind,
        &func.values[rhs.0 as usize].kind,
    ) else {
        return None;
    };
    (left.utf16_len().saturating_add(right.utf16_len()) <= JOINED_MAX).then(|| left.concat(right))
}

/// Whether a set is one value that can be written as a literal.
///
/// A singleton at zero that may be negative zero is *two* values as far as
/// anything observable goes — `1 / -0` and `1 / 0` differ — and the interval
/// cannot say which. Refusing to fold it is the only safe reading.
fn exactly_one_value(facts: Facts) -> bool {
    facts.is_singleton()
        && !facts.maybe_nan
        && facts.lo.is_finite()
        && !(facts.lo == 0.0 && facts.maybe_negative_zero)
}

/// Decide a branch whose condition is already a constant, so the arm nothing can
/// enter stops being part of the program.
///
/// **A constant comparison is the `typeof` family**, and it is how a copy of a
/// generic produces *invalid HIR*. A copy knows what its type parameter binds, so
/// `typeof held` in `bare<str>` lowers to the constant `"string"` -- and the
/// comparison beside it was left as a runtime `eq` of two constants, with the arm
/// behind it lowered as written:
///
/// ```text
/// %1 = const "string"
/// %2 = const "number"
/// %3 = eq %1, %2 : bool
/// br %3, b1, b2
/// b1: %5 = mul %0, 2        <- %0 is a string
/// ```
///
/// `OperandsDiffer { op: "*", left: Managed(String), right: Float }`, and
/// `emit-c` then refuses **the whole program** rather than one function:
///
/// ```ts
/// function bare<S>(value: S): number {
///   const held: S = value;
///   return typeof held === "number" ? held * 2 : 0;
/// }
/// export function bareText(word: string): number { return bare(word); }
/// ```
///
/// `lower::statically_decided` cannot see it and should not be asked to: it reads
/// the *checker's* type for the condition, and the checker is typing the
/// declaration, where `S` may perfectly well be a number. The fact only exists
/// once a copy has substituted, which is after lowering.
///
/// # Constants and reflexive equality
///
/// A float comparison has `NaN` and two zeroes in it, and the reasoning for those
/// is [`exactly_one_value`]'s, over intervals the analysis proved. Nothing here
/// needs it: `typeof` compares literals, and a concrete value whose
/// representation excludes NaN equals itself. This can become visible after
/// signature narrowing: a NaN check that `Object.is` needed for a double is
/// false for its integer result. See [`known_equality`].
///
/// # Why here, before `dce::prune_unreachable_blocks`
///
/// Because that is what removes the block, and `dce::eliminate` is what then
/// removes the operation with nothing listing it. Folding later leaves the `mul`
/// in the value arena, and `verify::check_operands` walks the arena rather than
/// the block graph -- so a fold after pruning would decide the branch and still
/// report the program invalid.
pub fn decided_branches(program: &mut super::Program) -> usize {
    program.funcs.iter_mut().map(decide).sum()
}

/// Fold the tag of a literal just substituted for a read, then let the
/// ordinary constant comparisons take the branch it decides.
pub(super) fn after_constant_reads(func: &mut Func) -> usize {
    let mut folded = 0;
    for index in 0..func.values.len() {
        let kind = match func.values[index].kind {
            OpKind::TagOf { value } => {
                let tag = match func.value(value).kind {
                    OpKind::ConstNull => super::tags::NULL,
                    OpKind::ConstUndefined => super::tags::UNDEFINED,
                    _ => continue,
                };
                OpKind::ConstInt(i128::from(tag))
            }
            OpKind::Binary {
                op: op @ (BinOp::Eq | BinOp::Ne),
                lhs,
                rhs,
            } => {
                let Some(equal) = literal_double_equality(func, lhs, rhs) else {
                    continue;
                };
                OpKind::ConstBool(equal == (op == BinOp::Eq))
            }
            _ => continue,
        };
        func.values[index].kind = kind;
        folded += 1;
    }
    let analysis = super::flow::analyze(func);
    folded + fold(func, &analysis) + decide_primitive_dispatch(func)
}

fn literal_double_equality(func: &Func, lhs: ValueId, rhs: ValueId) -> Option<bool> {
    let (left, right) = (func.value(lhs), func.value(rhs));
    match (&left.kind, &right.kind) {
        (OpKind::ConstFloat(a), OpKind::ConstFloat(b))
            if left.ty == HirType::NUMBER && right.ty == HirType::NUMBER =>
        {
            // Ordered equality makes NaN unequal and the two zeros equal.
            Some(a.partial_cmp(b) == Some(std::cmp::Ordering::Equal))
        }
        _ => None,
    }
}

fn decide(func: &mut Func) -> usize {
    decide_with(func, false)
}

/// Retire the comparisons whose only purpose was primitive dispatch.
pub(super) fn decide_primitive_dispatch(func: &mut Func) -> usize {
    decide_with(func, true)
}

fn decide_with(func: &mut Func, primitive_dispatch: bool) -> usize {
    let mut decided = 0;
    for index in 0..func.values.len() {
        let super::OpKind::Binary { op, lhs, rhs } = func.values[index].kind else {
            continue;
        };
        let answer = match op {
            BinOp::Eq | BinOp::Ne => {
                known_equality(func, lhs, rhs).map(|equal| equal == (op == BinOp::Eq))
            }
            _ => None,
        };
        let answer = answer.or_else(|| {
            primitive_dispatch
                .then(|| primitive_comparison(func, op, lhs, rhs))
                .flatten()
        });
        let Some(answer) = answer else {
            continue;
        };
        func.values[index].kind = OpKind::ConstBool(answer);
        decided += 1;
    }
    decided + constant_branches(func)
}

pub(super) fn constant_branches(func: &mut Func) -> usize {
    // Collected first: the decision reads the value arena and the rewrite writes
    // the block list, and one loop cannot hold both.
    let taken: Vec<(usize, super::Terminator)> = func
        .blocks
        .iter()
        .enumerate()
        .filter_map(|(at, block)| {
            let super::Terminator::Branch {
                cond,
                then_target,
                then_args,
                else_target,
                else_args,
            } = &block.terminator
            else {
                return None;
            };
            let OpKind::ConstBool(answer) = func.values[cond.0 as usize].kind else {
                return None;
            };
            let (target, args) = if answer {
                (*then_target, then_args)
            } else {
                (*else_target, else_args)
            };
            Some((
                at,
                super::Terminator::Jump {
                    target,
                    args: args.clone(),
                },
            ))
        })
        .collect();
    let decided = taken.len();
    for (at, terminator) in taken {
        func.blocks[at].terminator = terminator;
    }
    decided
}

fn primitive_comparison(func: &Func, op: BinOp, lhs: ValueId, rhs: ValueId) -> Option<bool> {
    let left = func.value(lhs);
    let right = func.value(rhs);
    match (&left.kind, &right.kind) {
        (OpKind::ConstBool(left), OpKind::ConstBool(right))
            if matches!(op, BinOp::Eq | BinOp::Ne) =>
        {
            Some((left == right) == (op == BinOp::Eq))
        }
        (OpKind::ConstInt(l), OpKind::ConstInt(r))
            if left.ty == right.ty
                && left.ty
                    == (HirType::Int {
                        bits: 32,
                        signed: true,
                    }) =>
        {
            let (left, right) = (i32::try_from(*l).ok()?, i32::try_from(*r).ok()?);
            match op {
                BinOp::Ge => Some(left >= right),
                BinOp::Gt => Some(left > right),
                BinOp::Le => Some(left <= right),
                BinOp::Lt => Some(left < right),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Whether equality is known from constants or the identity of one SSA value.
///
/// `typeof` produces string constants; simplified erased tags are integer
/// constants. A concrete reference or an exact scalar equals itself. Floats
/// and erased values can contain NaN, and a presence wrapper requires its own
/// definedness and payload proof.
///
/// `None` for anything else, including two constants of *different* kinds: saying
/// `false` for those would be a claim about coercion rather than a fact about the
/// values.
fn known_equality(func: &Func, lhs: ValueId, rhs: ValueId) -> Option<bool> {
    if lhs == rhs
        && matches!(
            func.value(lhs).ty,
            HirType::Managed(_)
                | HirType::NativePointer(_)
                | HirType::Bool
                | HirType::Int { .. }
                | HirType::BigInt
        )
    {
        return Some(true);
    }
    match (
        &func.values[lhs.0 as usize].kind,
        &func.values[rhs.0 as usize].kind,
    ) {
        (OpKind::ConstString(a), OpKind::ConstString(b)) => Some(a == b),
        // Two integers of one type compare exactly. A tag read the erasure
        // decided is one: `typeof value === "number"` on an erased number
        // becomes `eq 2, 2` once `simplify` folds the tag, and the branch is
        // then as decided as a `typeof` of a generic copy's literal.
        (OpKind::ConstInt(a), OpKind::ConstInt(b))
            if func.values[lhs.0 as usize].ty == func.values[rhs.0 as usize].ty =>
        {
            Some(a == b)
        }
        // Two null references are one pointer. A pointer type holds only one
        // of `null` and `undefined` -- a union with both is erased -- so the
        // other constant cannot be beside it here. The absence an optional
        // chain reads back from a field scalarize made a constant
        // (`simplify::erased_tags`) meets the null it is compared with.
        (OpKind::ConstNull, OpKind::ConstNull)
            if matches!(func.values[lhs.0 as usize].ty, super::HirType::Managed(_))
                && func.values[lhs.0 as usize].ty == func.values[rhs.0 as usize].ty =>
        {
            Some(true)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{BinOp, Func, HirType, OpKind, ValueId, decide};
    use crate::hir::{
        Absent, Block, ManagedType, Op, Param, ParamShape, Terminator, native::Pointee,
    };
    use nts_diagnostics::{Location, SourceId, Span};
    use nts_semantic_schema::{Origin, TypeId};

    #[test]
    fn self_equality_folds_only_for_reflexive_representations() {
        let cases = [
            (HirType::Managed(ManagedType::Object(TypeId(0))), true),
            (HirType::Managed(ManagedType::String), true),
            (HirType::Managed(ManagedType::Symbol), true),
            (HirType::NativePointer(Pointee::Void), true),
            (HirType::Bool, true),
            (
                HirType::Int {
                    bits: 32,
                    signed: true,
                },
                true,
            ),
            (HirType::BigInt, true),
            (HirType::NUMBER, false),
            (HirType::Erased, false),
            (HirType::PossiblyUndefined(Box::new(HirType::NUMBER)), false),
        ];
        let origin = Origin::source(Location {
            file: SourceId(0),
            span: Span::new(0, 1),
        });
        let op = |kind, ty| Op {
            kind,
            ty,
            origin: origin.clone(),
        };
        let compare = |op| OpKind::Binary {
            op,
            lhs: ValueId(0),
            rhs: ValueId(0),
        };
        for (ty, reflexive) in cases {
            let mut func = Func {
                name: "compare_parameter".to_owned(),
                params: vec![Param {
                    name: "value".to_owned(),
                    ty: ty.clone(),
                    origin: origin.clone(),
                    shape: ParamShape::Ordinary,
                    known: super::Facts::TOP,
                    written: None,
                }],
                return_type: HirType::Bool,
                written_return: None,
                written_return_elements: Vec::new(),
                validation: None,
                result_absent: Absent::Impossible,
                values: vec![
                    op(OpKind::Param(0), ty.clone()),
                    op(compare(BinOp::Eq), HirType::Bool),
                    op(compare(BinOp::Ne), HirType::Bool),
                ],
                blocks: vec![Block {
                    params: Vec::new(),
                    ops: vec![ValueId(0), ValueId(1), ValueId(2)],
                    terminator: Terminator::Return(Some(ValueId(1))),
                }],
                origin: origin.clone(),
                exported: true,
                initializes_receiver: false,
                raises: false,
                abstract_declaration: false,
                async_result: None,
                frame: None,
                obligations: Vec::new(),
                exact: rustc_hash::FxHashMap::default(),
            };

            let folded = decide(&mut func);
            for (id, bin, equal) in [
                (ValueId(1), BinOp::Eq, true),
                (ValueId(2), BinOp::Ne, false),
            ] {
                let expected = if reflexive {
                    OpKind::ConstBool(equal)
                } else {
                    compare(bin)
                };
                assert_eq!(func.value(id).kind, expected, "{bin:?} on {ty:?}");
            }
            assert_eq!(folded, usize::from(reflexive) * 2, "{ty:?}");
        }
    }
}
