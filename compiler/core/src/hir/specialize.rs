//! Choosing an integer representation where one is provable.
//!
//! # What this pass is allowed to assume
//!
//! Nothing. [`flow::analyze`] proves what it proves, and every decision here
//! is downstream of a proof. Where the proof is absent the value stays an `f64`,
//! which is always correct and sometimes slower — the only acceptable direction
//! for the error.
//!
//! # Why the decision is per class and not per value
//!
//! A block parameter and every argument passed to it are one storage location
//! seen from different edges. Deciding them separately would let a header
//! parameter be an `i32` while a back edge hands it a `double`, which is not a
//! conversion problem but a wrong program: the two disagree about what the bits
//! mean.
//!
//! So values are first joined into classes by the edges that connect them, and a
//! class becomes an integer only if *every* member is provably an integer. One
//! unprovable member sinks the class — which is the right answer, because the
//! alternative is a conversion on a loop back edge, every iteration, to save
//! arithmetic that was only worth saving because it was cheap.
//!
//! # Where conversions come from
//!
//! Only from uses, never from edges. An edge cannot need one, by the paragraph
//! above. What can need one is an integer feeding a floating-point operation, a
//! call (signatures are not specialized), or a return. Each is one instruction,
//! and each is visible in the emitted code.

use rustc_hash::{FxHashMap, FxHashSet};

use super::facts;
use super::flow::Analysis;
use super::{Absent, BinOp, Block, Callee, Func, HirType, Op, OpKind, UnOp, ValueId};

/// Bounds of the representations this pass will choose.
const I32_MIN: f64 = -2_147_483_648.0;
const I32_MAX: f64 = 2_147_483_647.0;
/// The largest `uint32`, for the same reason.
const U32_MAX: f64 = 4_294_967_295.0;

/// What one pass achieved, for the report `nts` prints and the tests assert on.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Report {
    /// Values that became integers.
    pub specialized: usize,
    /// Conversions the choice cost.
    pub conversions: usize,
}

/// Disjoint sets over values, for "these must agree about representation".
struct Classes {
    parent: Vec<u32>,
}

impl Classes {
    fn new(len: usize) -> Self {
        Self {
            parent: (0..u32::try_from(len).unwrap_or(u32::MAX)).collect(),
        }
    }

    fn find(&mut self, value: u32) -> u32 {
        let mut root = value;
        while self.parent[root as usize] != root {
            root = self.parent[root as usize];
        }
        // Path compression, so a long chain of block parameters through nested
        // loops does not make this quadratic.
        let mut current = value;
        while self.parent[current as usize] != root {
            let next = self.parent[current as usize];
            self.parent[current as usize] = root;
            current = next;
        }
        root
    }

    fn union(&mut self, a: u32, b: u32) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            self.parent[b as usize] = a;
        }
    }
}

/// Rewrite a function to use integers wherever that is provable.
/// Whether this operation is a call whose single target the compilation cannot
/// see, so its result keeps the representation its *declared* type promises.
///
/// `Callee::Closure` and `Callee::Virtual` both go through a table of untyped
/// pointers, so the call spells the signature it is making -- and the
/// implementation on the other side was emitted from the declared function
/// type, which nothing narrowed. Narrowing the result spelled `int32_t (*)(...)`
/// for a `Closure0__call` that returns `double`, and the answer was read out of
/// the wrong register: `h.fn(21)` gave 7.3e8 where node gives 42.
///
/// The mirror of this rule was already here for *arguments*, in
/// [`insert_conversions`]: a callee this compilation does not define takes a
/// `number` as a double, because that is the ABI a declaration promises. The
/// result had no such rule.
fn dispatched(kind: &OpKind) -> bool {
    matches!(
        kind,
        OpKind::Call {
            callee: super::Callee::Closure { .. } | super::Callee::Virtual { .. },
            ..
        }
    )
}

#[expect(clippy::too_many_lines, reason = "over 100 lines once formatted")]
pub fn specialize(
    func: &mut Func,
    analysis: &Analysis,
    expected: &super::signatures::Expected,
) -> Report {
    let count = func.values.len();
    let mut classes = Classes::new(count);

    join_edges(func, &mut classes);

    // What each value could be on its own, ignoring the company it keeps.
    let observed = super::zero_sign::observed(func);
    let eligible: Vec<Option<u8>> = (0..count)
        .map(|index| width_of(func, analysis, &observed, index))
        .collect();

    // A comparison joins its two operands to each other, but not to its result,
    // which is a bool whatever they are. Without this, `i < 1000` leaves the
    // literal an integer and `i` a double and the loop pays a conversion every
    // iteration to compare them — and, worse, a lone constant compared against
    // an unprovable double gets specialized for no benefit at all.
    //
    // Arithmetic operands are deliberately *not* joined. They were, and it cost
    // more than it saved: in `for (let i = 0; i < 1000; i++) total += i`, the
    // accumulator is not provably bounded — it grows by an amount the analysis
    // cannot relate to the iteration count — so joining `total` to `i` sank the
    // counter with it and the loop specialized nothing. Left apart, the counter
    // and its comparison become integers and only the accumulation pays a
    // conversion. Safety does not depend on this: an arithmetic operation is
    // integer-eligible only if its operands are *provably* integral, so any
    // conversion it needs is exact.
    for value in &func.values {
        if let OpKind::Binary { op, lhs, rhs } = &value.kind
            && op.is_comparison()
            // ...unless one side is a function parameter. Its representation is
            // the signature, so it can never move, and joining to it can only
            // drag the other side down with it. `for (i = 0; i < limit; i++)`
            // with `limit: 100` would otherwise specialize nothing at all: the
            // counter is provable, the parameter is immovable, and the class is
            // only as good as its worst member. Converting the parameter at the
            // comparison costs one instruction, which the C compiler hoists out
            // of the loop because it does not change.
            && !is_parameter(func, *lhs)
            && !is_parameter(func, *rhs)
            // ...or a constant. A constant is no storage location: each
            // comparison can have it at its own type (`comparison_type` brings
            // it there, or compares in doubles where it does not fit), so it
            // has no reason to agree with anything. Joining it made it carry
            // its other comparisons' constants into this class. `new
            // Uint8Array(length)` checks `length` against -1 and 2^53, and 2^53
            // is no integer, so a `const length = 4096` that also bounds `for
            // (i < length)` sank the loop's counter to a double: the `bytes`
            // row's inner loop, 47% of its count on Wasm (2.13x node to 1.13x).
            && !is_constant(func, *lhs)
            && !is_constant(func, *rhs)
            // ...or a side that cannot be an integer, for the parameter's
            // reason: it never moves, so joining to it can only drag the other
            // side down, and the comparison gains nothing -- one side is a
            // double either way. Converting the provable side at the comparison
            // costs one instruction; joining made it a double everywhere.
            // `utf8Decode`'s `bytesSeen === bytesNeeded` compared a counter the
            // analysis cannot bound (`bytesSeen++`) with a state that is only
            // ever 0 to 3, and every comparison `bytesNeeded` took part in was
            // made in doubles (node-utf8 on Wasm, the decoder's state machine
            // at 1.18x node with equal instructions).
            && eligible[lhs.0 as usize].is_some()
            && eligible[rhs.0 as usize].is_some()
            // ...or a side that is already an integer the other does not fit,
            // for the same reason. `new Array(n - 1)` compares its length with
            // the length's own `ToUint32`: joined, `n - 1` became a `u32` too,
            // and a negative one was equal to what it wraps to.
            && holds(func, analysis, *lhs, *rhs)
            && holds(func, analysis, *rhs, *lhs)
        {
            classes.union(lhs.0, rhs.0);
        }
    }

    let pinned = pinned_widths(func, analysis, &mut classes, count);
    let unsigned = unsigned_classes(func, analysis, &mut classes, count);
    let is_signed = |root| match pinned.get(&root).copied().flatten() {
        Some((_, signed)) => signed,
        None => !unsigned.contains(&root),
    };

    // A class is only as good as its worst member, and needs the widest
    // representation any member asked for.
    let mut verdict: FxHashMap<u32, Option<u8>> = FxHashMap::default();
    for (index, own) in eligible.iter().enumerate() {
        // An infeasible predecessor contributes no runtime value and cannot
        // constrain the representation of reachable members in its phi class.
        // Sparse flow proves these parameters BOTTOM; treating that as an
        // unprovable float made an unreachable exit de-specialize its loop.
        if analysis
            .get(ValueId(u32::try_from(index).unwrap_or(0)))
            .is_bottom()
        {
            continue;
        }
        let root = classes.find(u32::try_from(index).unwrap_or(0));
        let own = match own {
            Some(32) if is_signed(root) => {
                Some(signed_operation_width(&func.values[index].kind, analysis))
            }
            _ => *own,
        };
        let slot = verdict.entry(root).or_insert(Some(32));
        *slot = match (*slot, own) {
            (Some(a), Some(b)) => Some(a.max(b)),
            _ => None,
        };
    }

    refuse_classes_that_disagree_with_a_pinned_member(&pinned, &mut verdict);

    // A class with no arithmetic in it has nothing to make faster. Specializing
    // one costs a conversion at every use and saves nothing — which is exactly
    // what a lone `const 5` compared against a double was doing.
    //
    // Arithmetic reaches a class in two ways, and both have to count. The
    // obvious one is *being* the arithmetic. The other is *feeding* it: a code
    // unit multiplied by something, an `indexOf` added to a total. Arithmetic
    // operands are deliberately not joined into one class -- doing that let one
    // unprovable operand sink the other -- so an operand sits in a class of its
    // own, and judging that class on its own contents says it has nothing to
    // gain. It has: the conversion at the use is the thing being avoided.
    //
    // A constant pays by itself. Its conversions cost nothing -- `convert`
    // makes a constant of the wanted type rather than an instruction -- so
    // an integral one is an integer wherever an integer is wanted and a
    // double wherever a double is, use by use. Comparisons no longer join it
    // to anything (above), and without this a constant compared somewhere
    // stayed a double at every other use: an array length, a loop bound
    // read past its comparison (`growth-fixed`'s 2048, +67% on Wasm until
    // this).
    let mut worthwhile: FxHashMap<u32, bool> = FxHashMap::default();
    for (index, value) in func.values.iter().enumerate() {
        let pays = match &value.kind {
            OpKind::Binary { op, .. } => !op.is_comparison(),
            OpKind::Unary { .. } | OpKind::BlockParam(_) | OpKind::ConstFloat(_) => true,
            _ => false,
        };
        if !pays {
            continue;
        }
        worthwhile.insert(classes.find(u32::try_from(index).unwrap_or(0)), true);
        for operand in super::verify::operands(&value.kind) {
            worthwhile.insert(classes.find(operand.0), true);
        }
    }

    let mut report = Report::default();
    for (index, member_eligible) in eligible.iter().enumerate().take(count) {
        let id = ValueId(u32::try_from(index).unwrap_or(0));
        // An infeasible member may share a representation class with a live
        // block parameter through a control-flow edge. It does not constrain
        // the class verdict, so it must not inherit that verdict either: its
        // value never exists at runtime, and its storage operation may have a
        // different fixed representation (for example an ArrayGet from a
        // Float64 array in a zero-iteration loop).
        if analysis.get(id).is_bottom() || member_eligible.is_none() {
            continue;
        }
        let root = classes.find(u32::try_from(index).unwrap_or(0));
        let Some(Some(bits)) = verdict.get(&root).copied() else {
            continue;
        };
        if !worthwhile.get(&root).copied().unwrap_or(false) {
            continue;
        }
        // An already-integer member is why the class could be specialized at
        // this width at all; it keeps the type it arrived with, signedness
        // included, because that type is the thing being agreed *with*.
        if let HirType::Int { .. } = func.values[index].ty {
            continue;
        }
        if dispatched(&func.values[index].kind) {
            continue;
        }
        report.specialized += 1;
        func.values[index].ty = HirType::Int {
            bits,
            signed: is_signed(root),
        };
        // A float constant that is provably whole is an integer constant. Left
        // as a float it would be converted back on every use.
        if let OpKind::ConstFloat(value) = func.values[index].kind {
            #[allow(clippy::cast_possible_truncation)]
            let exact = value as i128;
            func.values[index].kind = OpKind::ConstInt(exact);
        }
    }

    // A coercion whose operand is already provably in range is a truncation,
    // and C spells that as a cast. The general helper exists for values that
    // might be anything at all — NaN, an infinity, 1e21 — and a value proven not
    // to be any of those should not pay for the possibility.
    //
    // The range is what has to be proven, not integrality: `(int32_t)3.7` is
    // `3`, which is exactly what `ToInt32(3.7)` is.
    for index in 0..count {
        if let OpKind::Call {
            callee: Callee::External(name),
            args,
            frame: None,
        } = &func.values[index].kind
            && name == "nts_to_uint8_clamped"
            && let [operand] = args.as_slice()
            && fits_integer(analysis, *operand, 8, false)
        {
            func.values[index].kind = OpKind::Convert(*operand);
            continue;
        }
        let OpKind::Unary {
            op: op @ (UnOp::ToInt32 | UnOp::ToUint32),
            operand,
        } = func.values[index].kind
        else {
            continue;
        };
        // Only where specialization gave the result an int32 to be converted
        // *to*; a `Convert` to `f64` would be a different operation entirely.
        let HirType::Int { bits: 32, signed } = func.values[index].ty else {
            continue;
        };
        // Two ranges intersected: where the coercion is the identity, and what
        // the result type holds. `ToInt32` is the identity below 2^31 and
        // wraps above it; `ToUint32` is the identity above zero and wraps
        // below. The result's signedness is decided by the *value* range, so
        // `x >>> 3` on a small number lands in a signed int32 and is still a
        // plain cast.
        let (low, high) = match op {
            UnOp::ToInt32 => (if signed { I32_MIN } else { 0.0 }, I32_MAX),
            _ => (0.0, if signed { I32_MAX } else { U32_MAX }),
        };
        // The exact range, with no slack. C leaves a float-to-integer
        // conversion undefined when the truncated value does not fit, so an
        // operand allowed to reach `I32_MAX + 1` is one whose cast is undefined
        // on the boundary -- and `ToInt32` is defined there, by wrapping. What
        // slack would buy is a fractional value just past the bound, which is
        // not a shape programs have.
        //
        // A conversion is exact, so an operand that may hold a fraction or a
        // `-0` is truncated and says so: a backend that holds the result as a
        // double leaves an exact one out. One that is an integer already holds
        // neither, whatever its facts say of the number it stands for: `-0` is
        // what they say of `-flag`.
        let whole = matches!(func.values[operand.0 as usize].ty, HirType::Int { .. })
            && analysis.is_within(operand, low, high);
        if whole || analysis.is_integral_within(operand, low, high) {
            func.values[index].kind = OpKind::Convert(operand);
        } else if analysis.is_within(operand, low, high) {
            func.values[index].kind = OpKind::Unary {
                op: UnOp::Trunc,
                operand,
            };
        }
    }

    report.conversions = insert_conversions(func, analysis, expected);
    report
}

/// Edges: a block parameter and every argument passed to it are one location.
///
/// Except a function parameter, for the reason a comparison in [`specialize`]
/// does not join one either: its representation is the signature, so joining it
/// pins the class to the signature's width and can only drag the block
/// parameter down. `let at = offset` before a loop that adds to `at` is
/// that shape: `offset` narrowed to an `i32`, the count needed 64 bits, the
/// class disagreed with its pinned member and stayed a double -- `utf8Write`'s
/// output position, every byte. Left apart, the block parameter takes the
/// width its own facts allow, which include the argument's, and the edge
/// converts: once, on the way into the loop.
fn join_edges(func: &Func, classes: &mut Classes) {
    for block in &func.blocks {
        for (target, args) in edges(block) {
            for (param, arg) in func.blocks[target].params.iter().zip(args) {
                if !is_parameter(func, *arg) {
                    classes.union(param.0, arg.0);
                }
            }
        }
    }
}

/// Whether a value is one of the function's own parameters.
fn is_parameter(func: &Func, value: ValueId) -> bool {
    matches!(func.values[value.0 as usize].kind, OpKind::Param(_))
}

/// The edges a block's terminator carries, as (target, arguments).
fn edges(block: &Block) -> Vec<(usize, &[ValueId])> {
    match &block.terminator {
        super::Terminator::Jump { target, args } => vec![(target.0 as usize, args.as_slice())],
        super::Terminator::Branch {
            then_target,
            then_args,
            else_target,
            else_args,
            ..
        } => vec![
            (then_target.0 as usize, then_args.as_slice()),
            (else_target.0 as usize, else_args.as_slice()),
        ],
        super::Terminator::Return(_)
        | super::Terminator::Unreachable
        | super::Terminator::FellThrough => Vec::new(),
    }
}

/// The narrowest integer this value is provably within, if any.
/// Sink any class that cannot land on exactly what its pinned member is.
fn refuse_classes_that_disagree_with_a_pinned_member(
    pinned: &FxHashMap<u32, Option<(u8, bool)>>,
    verdict: &mut FxHashMap<u32, Option<u8>>,
) {
    for (root, requirement) in pinned {
        let allowed = match requirement {
            Some((bits, _)) => verdict.get(root).copied().flatten() == Some(*bits),
            None => false,
        };
        if !allowed {
            verdict.insert(*root, None);
        }
    }
}

/// What an already-integer member requires of its class.
///
/// Its type is not this pass's to change: a parameter's is the signature, an
/// array element's was decided by `elements`, a field's by `fields`. So a class
/// containing one may only be specialized *at that exact type* -- and if two
/// such members disagree, or the floats in the class need something wider, the
/// class stays as it is.
///
/// A member the type cannot hold disagrees with it as a second such member
/// does: a value that may be negative has 32 bits and is no `u32`.
///
/// `None` for a root means "disagreeing members, refuse"; an absent root has no
/// integer member and is free.
fn pinned_widths(
    func: &Func,
    analysis: &Analysis,
    classes: &mut Classes,
    count: usize,
) -> FxHashMap<u32, Option<(u8, bool)>> {
    let mut pinned: FxHashMap<u32, Option<(u8, bool)>> = FxHashMap::default();
    for index in 0..count {
        let HirType::Int { bits, signed } = func.values[index].ty else {
            continue;
        };
        let root = classes.find(u32::try_from(index).unwrap_or(0));
        match pinned.get(&root) {
            Some(Some(existing)) if *existing != (bits, signed) => {
                pinned.insert(root, None);
            }
            Some(None) => {}
            _ => {
                pinned.insert(root, Some((bits, signed)));
            }
        }
    }
    for index in 0..count {
        let value = ValueId(u32::try_from(index).unwrap_or(0));
        if !matches!(func.values[index].ty, HirType::Float { .. })
            || analysis.get(value).is_bottom()
        {
            continue;
        }
        if let Some(requirement) = pinned.get_mut(&classes.find(value.0))
            && let Some((bits, signed)) = *requirement
            && !fits_integer(analysis, value, bits, signed)
        {
            *requirement = None;
        }
    }
    pinned
}

/// Whether every number `value` can be is one an integer type holds.
fn fits_integer(analysis: &Analysis, value: ValueId, bits: u8, signed: bool) -> bool {
    let (least, greatest) = whole_numbers_of(bits, signed);
    analysis.is_integral_within_ignoring_zero_sign(value, least, greatest)
}

/// Whether `fixed` leaves `value` its number: it is no integer yet, or one of a
/// type that holds every number `value` can be.
fn holds(func: &Func, analysis: &Analysis, fixed: ValueId, value: ValueId) -> bool {
    match func.values[fixed.0 as usize].ty {
        HirType::Int { bits, signed } => fits_integer(analysis, value, bits, signed),
        _ => true,
    }
}

fn width_of(
    func: &Func,
    analysis: &Analysis,
    observed: &rustc_hash::FxHashSet<ValueId>,
    index: usize,
) -> Option<u8> {
    let id = ValueId(u32::try_from(index).unwrap_or(0));
    // A value that is *already* an integer is not a candidate -- its
    // representation was decided elsewhere -- but it is not an obstacle either,
    // and returning `None` for it made it one. A class is only as good as its
    // worst member, so a loop counter joined by an edge to a parameter that
    // `signatures` had just narrowed to `i32` was sunk to `f64` by the most
    // integral value in the function.
    //
    // `for (let i = start; i < end; i++)` over a parameter `start` is that
    // shape, and it is every scanning function that takes an offset. The
    // counter came out a double, entered the loop through a `convert`, was
    // converted back at the comparison, and incremented in floating point.
    //
    // So it contributes its own width and `pinned_width` refuses any class that
    // wants a different one, because that width is somebody else's decision.
    if let HirType::Int { bits, .. } = func.values[index].ty {
        return Some(bits);
    }
    if !matches!(func.values[index].ty, HirType::Float { .. }) {
        return None;
    }

    // `-0` and `0` are different doubles and the same integer, so a value that
    // might be `-0` cannot normally be one. Where nothing downstream can tell
    // the two apart it can: see `super::zero_sign` for what counts as telling.
    // Without this a product is stuck in floating point because `0 * -5` is
    // `-0`, and that one fact drags an entire accumulator with it.
    let integral = |value: ValueId, lo: f64, hi: f64| {
        if observed.contains(&value) {
            analysis.is_integral_within(value, lo, hi)
        } else {
            analysis.is_integral_within_ignoring_zero_sign(value, lo, hi)
        }
    };

    let provable = |value: ValueId| {
        integral(value, I32_MIN, I32_MAX) || integral(value, facts::SAFE_MIN, facts::SAFE_MAX)
    };

    let usable = match &func.values[index].kind {
        OpKind::Binary {
            op: BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Rem | BinOp::Min | BinOp::Max,
            lhs,
            rhs,
        } => {
            // The result being whole does not make the operands whole -- `7.0 /
            // 3.5` is `2` -- and converting an operand that is not would
            // silently truncate it.
            //
            // **And the operands being whole does not make the result usable**,
            // which is the half this was missing. `0 * -5` is `-0` and `-0 - 0`
            // is `-0`, from operands that are both provably integral; an integer
            // slot then loses a sign the program can see. `provable(id)` is the
            // same question asked of this value, so it stays lenient wherever
            // `observed` says nothing downstream can tell the zeros apart -- the
            // leniency the comment above this closure exists for is untouched.
            provable(id) && provable(*lhs) && provable(*rhs)
        }
        // **`Neg` is the operation that makes a `-0` out of a `+0`**, so asking
        // only about the operand could never see one: `const 0` is as integral
        // as a value gets. `facts::neg` records it -- "negating a zero produces
        // the other zero" -- and this is the reader that was not asking.
        //
        // Measured: `sign(-0)` where `sign` takes an `unknown` answered
        // `+Infinity` for `1 / a`, because the erased parameter and the whole
        // chain behind it narrowed to `i32`. Three test262 files in
        // `test/language` failed on it, and the census could not see them until
        // its harness stopped comparing with `!==`.
        OpKind::Unary {
            op: UnOp::Neg,
            operand,
        } => provable(id) && provable(*operand),
        // Always integral, and the middle two are the interesting half of this
        // pass. A coercion's result is an integer by construction whatever
        // reached it — the one place a value becomes provably integral with
        // nothing upstream having been provable, which is what makes `x | 0`
        // and `x & 1023` worth writing. A bitwise result is likewise int32 by
        // the language's definition rather than by inference, its operands
        // having been coerced on the way in.
        OpKind::Unary {
            op:
                UnOp::ToInt32
                | UnOp::ToUint32
                | UnOp::Floor
                | UnOp::Ceil
                | UnOp::Trunc
                | UnOp::Round
                | UnOp::Abs,
            ..
        }
        | OpKind::Binary {
            op: BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor | BinOp::Shl | BinOp::Shr | BinOp::UShr,
            ..
        }
        | OpKind::ConstFloat(_)
        | OpKind::BlockParam(_)
        // A length is a `uint32_t` in the header and cannot be anything else:
        // integral by construction, in `[0, 2^32 - 1]` by construction, never
        // NaN. Leaving it out mattered more than it looks -- a comparison joins
        // its two sides into one class, so `i < xs.length` put the counter in a
        // class with the length, and a class is only as good as its worst
        // member. The counter stayed a `double`, every index became an `fptoui`
        // of a floating-point induction variable, and LLVM's scalar evolution
        // cannot model one, so `benchmarks/cases/elementwise` never vectorized.
        | OpKind::Length(_)
        // A code unit proven inside its string is a `uint16`: integral, in
        // range, and not NaN. Leaving it a double drags whatever it is
        // multiplied into and added to along with it, and a loop-carried
        // `int -> double -> int` round trip costs more than everything else in
        // a scan put together. The `checked` case is not this: out of range is
        // NaN, and NaN is not an integer.
        | OpKind::StringUnitAt { checked: false, .. }
        // A call's result, where the callee *was* analyzed. That is now the
        // ordinary case rather than the exception: a function this program
        // defines has its returns in the interprocedural fixpoint, and one of
        // the runtime's own has known results. Where neither applies the facts
        // are TOP and the test below refuses on its own, so this arm does not
        // need to ask which case it is in.
        | OpKind::Call { .. } => true,

        // A field whose *storage* is an integer. `hir::fields` decided that
        // from every store in the program, so the load produces one and there
        // is nothing to convert -- and leaving it out of its class would sink
        // the class, because a class is only as good as its worst member.
        OpKind::FieldGet { .. } => matches!(func.values[id.0 as usize].ty, HirType::Int { .. }),

        // An element whose *storage* is an integer, decided by
        // `hir::elements` from every store in the program. The same rule as a
        // field's and for the same reason: the load already produces one, so
        // there is nothing to convert, and leaving it out of its class would
        // sink the class.
        //
        // Narrowing a *double* element with a conversion at the load was tried
        // and bought nothing -- the conversion costs what the floating-point
        // comparison did.
        OpKind::ArrayGet { .. } => matches!(func.values[id.0 as usize].ty, HirType::Int { .. }),

        // Everything else stays a double, for one of two reasons:
        //
        // - A parameter's representation is the function's ABI, and this pass
        //   does not get to change a signature. `hir::signatures` does, before
        //   this runs.
        // - Integer division is a different function from real division: `7 / 2`
        //   is `3.5` and C would say `3`. The analysis only proves a quotient
        //   whole when it is exact, but the margin is not worth what it buys.
        // DispatchSlot also stays f64: its native column is not known yet.
        _ => false,
    };

    if !usable {
        return None;
    }

    // The width a *result* takes, which is this pass's own decision and is
    // signed.
    //
    // Deliberately not the unsigned question. `Math.abs(x)` over an `i32` has
    // range `[0, 2^31]`, which fits `u32` -- and asking that here made the
    // result 32 bits while the emitter spelled it `int32_t`, so
    // `Math.abs(-2147483648)` negated in `int32_t` and became signed overflow.
    // `tests/programs/mathops` already carried a comment about that exact answer
    // coming out negative once before, which is how the regression was
    // recognised rather than debugged.
    let width = |value: ValueId| -> Option<u8> {
        if integral(value, I32_MIN, I32_MAX) {
            Some(32)
        } else if integral(value, facts::SAFE_MIN, facts::SAFE_MAX) {
            // Past 2^53 an `f64` cannot tell adjacent integers apart, so there
            // is nothing to prove and nothing to represent.
            Some(64)
        } else {
            None
        }
    };

    // The width an *operand* has to survive, which is a weaker question.
    //
    // An operand's representation was decided when it was produced; all this
    // asks is whether the operation is wide enough to receive it without
    // truncation. Thirty-two bits there is `int32_t` **or** `uint32_t`, and the
    // difference is two billion: `absences` bounds its counter with
    // `256 + (seed | 0)`, so `i` reaches 2^31 + 254 and its `i % 3` was
    // correctly a `uint32_t` remainder long before this pass was touched.
    // Asking the signed question about it widened 26 mentions of a 64-bit type
    // to 86 and changed no answer.
    let operand = |value: ValueId| -> Option<u8> {
        if integral(value, I32_MIN, I32_MAX) || integral(value, 0.0, U32_MAX) {
            Some(32)
        } else if integral(value, facts::SAFE_MIN, facts::SAFE_MAX) {
            Some(64)
        } else {
            None
        }
    };

    // The result's width is not the operation's width.
    //
    // `(sum * 31 + code) % 1000000007` is the ordinary hash: the remainder is
    // bounded by the divisor, so it fits `i32` however large the dividend is,
    // and the dividend is `3.1e10`. Taking the width from the *result* made the
    // `%` a 32-bit operation and inserted `(int32_t)` on the way in, so the sum
    // was truncated before the modulus ever ran. The answer was not merely
    // wrong, it was **negative**.
    //
    // `%` is the systematic case because its range does not depend on its left
    // operand at all. `+`, `-` and `*` reach it by cancellation -- `a - b` where
    // both are large and the difference is small -- and unary negation reaches
    // it at exactly one value, `-(-2147483648)`. All of them are here because
    // the rule is the same one: an operation is as wide as the widest value it
    // touches, and the result is only one of those.
    //
    // Bitwise operations and the coercions are not in this list and must not be.
    // Their result is `i32` by the language's definition rather than by
    // inference, and their operands are coerced to `i32` on the way in -- which
    // is a truncation the source asked for.
    let widest = match &func.values[index].kind {
        // Selecting a bounded operand does not make the other operand safe
        // to narrow before comparing it: min(uint32, 100) can answer 100 for
        // an input above INT32_MAX. Keep both operands in a signed width
        // that holds their full proved ranges, even when the result is small.
        OpKind::Binary {
            op: BinOp::Min | BinOp::Max,
            lhs,
            rhs,
        } => width(id)?.max(width(*lhs)?).max(width(*rhs)?),
        OpKind::Binary {
            op: BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Rem,
            lhs,
            rhs,
        } => width(id)?.max(operand(*lhs)?).max(operand(*rhs)?),
        OpKind::Unary {
            op: UnOp::Neg,
            operand: value,
        } => width(id)?.max(operand(*value)?),
        _ => width(id)?,
    };
    Some(widest)
}

/// The width of an operation initially eligible for 32 bits whose class
/// requires signed arithmetic. Reinterpreting a uint32 operand as an int32
/// changes the sign of a remainder or can make a negation overflow. The
/// wrapping add, subtract and multiply only observe the low bits.
fn signed_operation_width(kind: &OpKind, analysis: &Analysis) -> u8 {
    let fits = |value| analysis.is_within(value, I32_MIN, I32_MAX);
    match *kind {
        OpKind::Binary {
            op: BinOp::Rem,
            lhs,
            rhs,
        } if !fits(lhs) || !fits(rhs) => 64,
        OpKind::Unary {
            op: UnOp::Neg,
            operand,
        } if !fits(operand) => 64,
        _ => 32,
    }
}

/// One side an integer and the other a double: the one `==` [`usual_conversion`]
/// meets at the double, so that the integer is widened and the double kept.
fn an_integer_and_a_double(left: &HirType, right: &HirType) -> bool {
    matches!(
        (left, right),
        (HirType::Int { .. }, HirType::Float { .. }) | (HirType::Float { .. }, HirType::Int { .. })
    )
}

/// Add the conversions the new types require, and count them.
/// Make every store agree with the slot it writes into.
///
/// Specialization narrows a *slot* and the *value* that fills it independently,
/// and nothing put them back together. A field narrowed to `i32` was assigned a
/// `double`; an array of `double` was assigned an `i32`. The IR permitted it
/// because `verify::compatible` called any scalar compatible with any other,
/// and that rule existed because **C converts at an assignment and says
/// nothing** -- so the only backend that ever saw the mismatch was the one that
/// had to write the conversion down.
///
/// It is not a harmless untidiness. The LLVM backend chose the element type
/// from the stored value and emitted `store i64` into an array of doubles: the
/// same eight bytes, so nothing crashed, and every later read of that element
/// was an integer's bits read as a double. `erasure-stored-typed` answered
/// 1.3186118021857029e-314 where node answered 2668900000.
///
/// So the conversion belongs here, once, where both backends inherit it --
/// rather than in each backend, differently, where one of them can get it
/// wrong. `insert_conversions` next door does exactly this for operands,
/// arguments and returns; these are the three slots it did not cover.
pub fn reconcile_stores<S: std::hash::BuildHasher>(
    func: &mut Func,
    layouts: &[super::Layout],
    globals: &[super::Global],
    returns: &std::collections::HashMap<String, HirType, S>,
    expected: &super::signatures::Expected,
) -> usize {
    let mut blocks = std::mem::take(&mut func.blocks);
    let mut count = 0;

    for block in &mut blocks {
        let mut rewritten = Vec::with_capacity(block.ops.len());
        for &value in &block.ops {
            let kind = func.values[value.0 as usize].kind.clone();
            let produced = func.values[value.0 as usize].ty.clone();
            let updated = match kind {
                kind @ (OpKind::NativeMalloc { .. }
                | OpKind::NativeLoad { .. }
                | OpKind::NativeStore { .. }
                | OpKind::NativeBitStore { .. }
                | OpKind::NativeIndexAddress { .. }
                | OpKind::ArraySet { .. }) => {
                    memory_operands(func, &mut rewritten, &mut count, &kind)
                }
                // Both operands of an operator at one type, which C picks for
                // itself with its usual arithmetic conversions and never
                // mentions. The LLVM backend had to name a type for the
                // instruction, so it grew a copy of those rules -- C's
                // semantics living in a backend that should not know them.
                // Deciding it here means both backends read the same answer.
                // `==` and `!=` too between an integer and a double, by
                // widening the integer: the double may be `1.5` or `2^31`,
                // which no integer type holds, and an integer equals it only
                // where its double does. Nothing else -- they also compare
                // strings and references, which have no conversion, and two
                // integers of different signs would meet at C's unsigned
                // type, where `-1` equals `4294967295`. The bounds pass
                // narrows a code unit to `i32` after specialization typed what
                // it is compared with, so `s[i] === "x"` read as a unit
                // (`simplify`) reached the verifier as `i32 == f64`.
                OpKind::Binary { op: bin, lhs, rhs }
                    if (!matches!(bin, BinOp::Eq | BinOp::Ne | BinOp::Concat)
                        || (matches!(bin, BinOp::Eq | BinOp::Ne)
                            && an_integer_and_a_double(
                                &func.values[lhs.0 as usize].ty,
                                &func.values[rhs.0 as usize].ty,
                            )))
                        && func.values[lhs.0 as usize].ty != HirType::Erased
                        && func.values[rhs.0 as usize].ty != HirType::Erased =>
                {
                    let left = func.values[lhs.0 as usize].ty.clone();
                    let right = func.values[rhs.0 as usize].ty.clone();
                    // A comparison answers a bool whatever it compared, so the
                    // type the two meet at is theirs to decide; everything else
                    // works in the type of its own result.
                    let joint = if bin.is_comparison() {
                        usual_conversion(&left, &right)
                    } else {
                        produced
                    };
                    let lhs = convert(func, &mut rewritten, &mut count, lhs, &joint);
                    let rhs = convert(func, &mut rewritten, &mut count, rhs, &joint);
                    Some(OpKind::Binary { op: bin, lhs, rhs })
                }
                kind @ OpKind::Call { .. } => {
                    call_arguments(func, &mut rewritten, &mut count, &kind, expected)
                }
                // A number goes into an erased value as a `double`, because
                // that is what the payload holds -- the union's first member,
                // and the thing every reader of a `NTS_TAG_NUMBER` takes back
                // out. An integer reaching here was converted by whichever
                // backend was looking: C at the call to
                // `nts_value_of_number(double)`, LLVM with an explicit
                // `sitofp` in `payload_from`. It is one fact about the tag
                // contract, so it belongs where the contract is.
                OpKind::Erase { value: erased, .. }
                    if matches!(func.values[erased.0 as usize].ty, HirType::Int { .. }) =>
                {
                    let want = HirType::Float { bits: 64 };
                    let erased = convert(func, &mut rewritten, &mut count, erased, &want);
                    Some(OpKind::Erase {
                        value: erased,
                        absent: Absent::Impossible,
                        slots: Absent::Impossible,
                    })
                }
                OpKind::GlobalSet {
                    global,
                    value: stored,
                } => globals.get(global as usize).map(|slot| {
                    let want = slot.ty.clone();
                    let stored = convert(func, &mut rewritten, &mut count, stored, &want);
                    OpKind::GlobalSet {
                        global,
                        value: stored,
                    }
                }),
                OpKind::FieldSet {
                    object,
                    field,
                    value: stored,
                } => {
                    let want = match &func.values[object.0 as usize].ty {
                        HirType::Managed(super::ManagedType::Object(ty)) => layouts
                            .iter()
                            .find(|layout| layout.types.contains(ty))
                            .and_then(|layout| layout.fields.get(field as usize))
                            .map(|slot| slot.ty.clone()),
                        _ => None,
                    };
                    want.map(|want| {
                        let stored = convert(func, &mut rewritten, &mut count, stored, &want);
                        OpKind::FieldSet {
                            object,
                            field,
                            value: stored,
                        }
                    })
                }
                _ => None,
            };
            if let Some(kind) = updated {
                func.values[value.0 as usize].kind = kind;
            }
            rewritten.push(value);
        }
        block.ops = rewritten;
    }

    func.blocks = blocks;
    count + reconcile_edges(func) + reconcile_fixed_results(func, returns)
}

/// Reconcile memory operands after numeric specialization. The allocation or
/// pointee owns the memory width, independently of the stored value's type.
fn memory_operands(
    func: &mut Func,
    rewritten: &mut Vec<ValueId>,
    count: &mut usize,
    kind: &OpKind,
) -> Option<OpKind> {
    let native_index = HirType::Int {
        bits: 64,
        signed: true,
    };
    match *kind {
        OpKind::NativeMalloc { bytes } => Some(OpKind::NativeMalloc {
            bytes: convert(func, rewritten, count, bytes, &HirType::NUMBER),
        }),
        OpKind::NativeLoad { pointer, index } | OpKind::NativeIndexAddress { pointer, index } => {
            let index = convert(func, rewritten, count, index, &native_index);
            Some(if matches!(kind, OpKind::NativeLoad { .. }) {
                OpKind::NativeLoad { pointer, index }
            } else {
                OpKind::NativeIndexAddress { pointer, index }
            })
        }
        // The same narrowing a `NativeStore` gets, for the op that has no
        // address. Without it the value arrives as an `f64` and the assignment
        // `p->ihl = v` is C converting a double to a four-bit field silently --
        // undefined where it does not fit, and invisible in a C-only test for
        // exactly the reason the `ArraySet` comment below records.
        OpKind::NativeBitStore {
            pointer,
            field,
            value: stored,
        } => {
            let HirType::NativePointer(pointee) = &func.value(pointer).ty else {
                return None;
            };
            let super::native::Pointee::Record(layout) = pointee.viewed() else {
                return None;
            };
            let super::native::Pointee::Bits { unit, .. } = layout.fields.get(field as usize)?.ty
            else {
                return None;
            };
            let stored = convert(func, rewritten, count, stored, &unit.representation());
            Some(OpKind::NativeBitStore {
                pointer,
                field,
                value: stored,
            })
        }
        OpKind::NativeStore {
            pointer,
            index,
            value: stored,
        } => match &func.value(pointer).ty {
            HirType::NativePointer(pointee) => {
                let element = pointee.element_type()?;
                let index = convert(func, rewritten, count, index, &native_index);
                let stored = convert(func, rewritten, count, stored, &element);
                Some(OpKind::NativeStore {
                    pointer,
                    index,
                    value: stored,
                })
            }
            _ => None,
        },
        // A packed bigint slot already holds the bits to write. Widen it only
        // when an operation asks for the bigint value, not at another store.
        OpKind::ArraySet { array, value, .. }
            if matches!(func.value(array).ty, HirType::Managed(super::ManagedType::View(kind)) if kind.is_bigint())
                && matches!(func.value(value).ty, HirType::Int { bits: 64, .. }) =>
        {
            None
        }
        OpKind::ArraySet {
            array,
            index,
            value: stored,
            checked,
        } => match func.values[array.0 as usize].ty.indexed_element() {
            // A view's slot has to agree with what is stored into it
            // for the same reason an array's does, and specialization
            // narrows a parameter without knowing where it will be
            // stored. Missing this put an `i32` into a `Float64Array`
            // -- which C converts silently at the assignment and LLVM
            // refuses outright, so only the second backend said so.
            Some(element) => {
                let want = element.clone();
                let stored = convert(func, rewritten, count, stored, &want);
                Some(OpKind::ArraySet {
                    array,
                    index,
                    value: stored,
                    checked,
                })
            }
            _ => None,
        },
        _ => None,
    }
}

fn call_arguments(
    func: &mut Func,
    rewritten: &mut Vec<ValueId>,
    count: &mut usize,
    call: &OpKind,
    expected: &super::signatures::Expected,
) -> Option<OpKind> {
    let OpKind::Call {
        callee,
        args,
        frame,
    } = call
    else {
        return None;
    };
    let frame = *frame;
    match callee {
        // A program function takes what its final signature says, which is
        // what `insert_conversions` converted every argument to. A width
        // narrowed after that -- the last bounds pass retypes a proven code
        // unit to `i32` -- reaches a `number` parameter still a double, so
        // the argument is converted again here. Only a number to a number:
        // nothing else narrows after specialization.
        super::Callee::Direct(name) | super::Callee::Virtual { declared: name, .. } => {
            let params = expected.get(name)?;
            Some(OpKind::Call {
                callee: callee.clone(),
                args: numeric_arguments(func, rewritten, count, args, params),
                frame,
            })
        }
        super::Callee::Closure { slot } => {
            let params =
                args.first()
                    .and_then(|receiver| match &func.values[receiver.0 as usize].ty {
                        HirType::Managed(super::ManagedType::Object(ty)) => {
                            expected.of_slot(*ty, *slot)
                        }
                        _ => None,
                    })?;
            Some(OpKind::Call {
                callee: callee.clone(),
                args: numeric_arguments(func, rewritten, count, args, params),
                frame,
            })
        }
        super::Callee::External(target) => {
            runtime_arguments(func, rewritten, count, target, args, frame)
        }
        super::Callee::Native(target) => {
            // Preserve malformed arity for the verifier rather than silently
            // dropping arguments with a zip over the signature.
            let args = args
                .iter()
                .enumerate()
                .map(|(at, arg)| {
                    // Past the declared parameters, the variadic tail's type.
                    // It is a declared type like any other, so the tail is
                    // converted exactly as a fixed argument is -- without it
                    // the arguments C promotes reached the call as whatever
                    // TypeScript had, which is a double for every number.
                    target.argument(at).map_or(*arg, |ty| {
                        convert(func, rewritten, count, *arg, &ty.representation())
                    })
                })
                .collect();
            Some(OpKind::Call {
                callee: callee.clone(),
                args,
                frame,
            })
        }
    }
}

/// Each number argument at its parameter's number type, where the two differ.
fn numeric_arguments(
    func: &mut Func,
    rewritten: &mut Vec<ValueId>,
    count: &mut usize,
    args: &[ValueId],
    params: &[HirType],
) -> Vec<ValueId> {
    let number = |ty: &HirType| matches!(ty, HirType::Int { .. } | HirType::Float { .. });
    args.iter()
        .enumerate()
        .map(|(at, &arg)| match params.get(at) {
            Some(want) if number(want) && number(&func.values[arg.0 as usize].ty) => {
                convert(func, rewritten, count, arg, want)
            }
            _ => arg,
        })
        .collect()
}

/// The arguments to a C runtime call, at the types C declares.
///
/// The signature is external and fixed -- `nts_array_new` takes a `double`
/// length whatever specialization narrowed ours to -- so the conversion is
/// forced rather than chosen. Forced or not, writing it in each backend is
/// writing it twice, and the two can be written differently.
fn runtime_arguments(
    func: &mut Func,
    rewritten: &mut Vec<ValueId>,
    count: &mut usize,
    target: &str,
    args: &[ValueId],
    frame: Option<u32>,
) -> Option<OpKind> {
    // A frame-placed call goes to the `_into` form, whose first parameter is
    // the storage, so every later index shifts by one.
    let (name, shift) = match frame {
        Some(_) => (super::runtime::into_form(target), 1),
        None => (target.to_owned(), 0),
    };
    if let Some(wrapped) = integer_element(func, rewritten, target, args, frame) {
        return Some(wrapped);
    }
    let declared = super::runtime::parameters(&name)?;
    let args = args
        .iter()
        .enumerate()
        .map(|(at, arg)| match declared.get(at + shift) {
            Some(Some(want)) => convert(func, rewritten, count, *arg, want),
            _ => *arg,
        })
        .collect();
    Some(OpKind::Call {
        callee: super::Callee::External(target.to_owned()),
        args,
        frame,
    })
}

/// A typed array's element, from a value specialization proved an integer.
///
/// Lowering names ECMAScript's `ToUint8` and its family for a store into an
/// integer view (`builtin::element_coercion`), because what it stores is a
/// `number`. Once that number is proven an integer, the helper's `double`
/// parameter forced a `convert : f64` and a call that undoes it: the ten byte
/// stores of `utf8Write`'s whole-string path spent 22.9% of the JVM's samples
/// in `toInt32` that way, an `i2d`, a range test, a `d2l` and a mask per byte.
/// C answered the same only because clang folded the static inline helper.
///
/// An integer's `ToUint8` is its low eight bits, so that is what the store is
/// written as: `ToInt32` (nothing on an `i32`), then a mask, or a shift pair
/// for a signed element, then a `Convert` to the element, which fits by
/// construction. A thirty-two bit element is the `ToInt32` or `ToUint32`
/// alone. Every backend already lowers each of those as a wrap, so none of
/// them learns a rule here.
///
/// Exact, because an integer this pass produces stands for a `number` and is
/// exact as one: converting it to a double first and wrapping that gives the
/// same bits.
fn integer_element(
    func: &mut Func,
    ops: &mut Vec<ValueId>,
    target: &str,
    args: &[ValueId],
    frame: Option<u32>,
) -> Option<OpKind> {
    let (bits, signed) = super::builtin::coerced_element(target)?;
    let [operand] = *args else {
        return None;
    };
    if frame.is_some() || !matches!(func.values[operand.0 as usize].ty, HirType::Int { .. }) {
        return None;
    }
    if bits == 32 {
        let op = if signed {
            UnOp::ToInt32
        } else {
            UnOp::ToUint32
        };
        return Some(OpKind::Unary { op, operand });
    }
    let int32 = HirType::Int {
        bits: 32,
        signed: true,
    };
    let origin = func.values[operand.0 as usize].origin.clone();
    let mut push = |func: &mut Func, kind: OpKind| push_op(func, ops, kind, &int32, &origin);
    let whole = if func.values[operand.0 as usize].ty == int32 {
        operand
    } else {
        push(
            func,
            OpKind::Unary {
                op: UnOp::ToInt32,
                operand,
            },
        )
    };
    let wrapped = if signed {
        let shift = push(func, OpKind::ConstInt(i128::from(32 - bits)));
        let raised = push(
            func,
            OpKind::Binary {
                op: BinOp::Shl,
                lhs: whole,
                rhs: shift,
            },
        );
        push(
            func,
            OpKind::Binary {
                op: BinOp::Shr,
                lhs: raised,
                rhs: shift,
            },
        )
    } else {
        let mask = push(func, OpKind::ConstInt((1 << bits) - 1));
        push(
            func,
            OpKind::Binary {
                op: BinOp::BitAnd,
                lhs: whole,
                rhs: mask,
            },
        )
    };
    Some(OpKind::Convert(wrapped))
}

/// The one type two operands of an operator meet at.
///
/// C's usual arithmetic conversions, because C is the oracle and this is what
/// it does silently at every mixed-type comparison: a `double` on either side
/// wins, then `bigint`, then the wider integer -- and at equal width the
/// unsigned one, which is C's rule rather than an arbitrary tiebreak. A `bool`
/// never wins, because it promotes.
///
/// This lived in the LLVM backend, which is the wrong place for it twice over:
/// it is a decision about what a program *means*, and a backend that makes it
/// is a backend the other one can disagree with.
fn usual_conversion(left: &HirType, right: &HirType) -> HirType {
    if left == right {
        return left.clone();
    }
    match (left, right) {
        (HirType::Float { bits: a }, HirType::Float { bits: b }) => {
            HirType::Float { bits: *a.max(b) }
        }
        (HirType::Float { .. }, _) => left.clone(),
        (_, HirType::Float { .. }) => right.clone(),
        (HirType::BigInt, _) | (_, HirType::BigInt) => HirType::BigInt,
        (
            HirType::Int {
                bits: a,
                signed: left_signed,
            },
            HirType::Int {
                bits: b,
                signed: right_signed,
            },
        ) => HirType::Int {
            bits: *a.max(b),
            signed: match a.cmp(b) {
                std::cmp::Ordering::Equal => *left_signed && *right_signed,
                std::cmp::Ordering::Greater => *left_signed,
                std::cmp::Ordering::Less => *right_signed,
            },
        },
        (HirType::Bool, other) | (other, HirType::Bool) => other.clone(),
        _ => left.clone(),
    }
}

/// Restore results whose representation is fixed by a native layout or ABI.
///
/// The call keeps the callee's type and a `Convert` narrows it, which is the
/// explicit form of what the call site used to assert on its own. Unchecked
/// until a closure came out fourteen times slower through LLVM than through C:
/// `Closure0__call` was defined returning `double` and called expecting `i32`,
/// because the definition read the callee and the call site read the operation.
///
/// LLVM verified that -- with opaque pointers a call carries its own signature
/// and may disagree with its callee -- and then could not inline a call whose
/// signature disagrees, so a one-line arrow function stayed a real call in the
/// innermost loop. C converts at the assignment and never had to notice.
fn reconcile_fixed_results<S: std::hash::BuildHasher>(
    func: &mut Func,
    returns: &std::collections::HashMap<String, HirType, S>,
) -> usize {
    let disagreeing: Vec<(ValueId, HirType)> = func
        .values
        .iter()
        .enumerate()
        .filter_map(|(at, op)| {
            let declared = match &op.kind {
                OpKind::NativeLoad { pointer, .. } => match &func.value(*pointer).ty {
                    HirType::NativePointer(pointee) => pointee.element_type()?,
                    _ => return None,
                },
                OpKind::Call {
                    callee: super::Callee::Native(target),
                    ..
                } => target.call_result(),
                OpKind::Call {
                    callee: super::Callee::Direct(name),
                    ..
                } => returns.get(name)?.clone(),
                // The runtime's return, for the same reason as its parameters:
                // `nts_math_pow` returns a `double` into an operation carrying
                // `bigint`, and C converted that at the assignment silently.
                OpKind::Call {
                    callee: super::Callee::External(name),
                    frame,
                    ..
                } => {
                    let name = match frame {
                        Some(_) => super::runtime::into_form(name),
                        None => name.clone(),
                    };
                    super::runtime::result(&name)?.clone()
                }
                _ => return None,
            };
            let declared = &declared;
            // Two references are two pointers however their types relate, so
            // there is nothing between them to convert -- and manufacturing a
            // value for the upcast would give one object two SSA names, which
            // every pass that follows a reference would then see as two
            // objects. `convert` says the same thing next door; this path did
            // not, and `ref(): this` became a `Convert` from one class to
            // another that the C backend could only refuse.
            if declared.is_managed() && op.ty.is_managed() {
                return None;
            }
            (*declared != op.ty).then(|| {
                (
                    ValueId(u32::try_from(at).unwrap_or(u32::MAX)),
                    declared.clone(),
                )
            })
        })
        .collect();

    let mut count = 0;
    for (call, declared) in disagreeing {
        let produced = func.values[call.0 as usize].ty.clone();
        let origin = func.values[call.0 as usize].origin.clone();
        let narrowed = ValueId(u32::try_from(func.values.len()).unwrap_or(u32::MAX));

        // Every reader moves to the conversion -- done *before* the conversion
        // exists, so its own operand is not rewritten to itself.
        for op in &mut func.values {
            super::simplify::substitute(&mut op.kind, |v| if v == call { narrowed } else { v });
        }
        for block in &mut func.blocks {
            super::simplify::substitute_terminator(&mut block.terminator, |v| {
                if v == call { narrowed } else { v }
            });
        }

        // **`Convert` is a numeric conversion, and an erasure is not one.**
        // This bridged every disagreement with it, so a call whose declared
        // result is a `double` reaching readers that expect an erased value
        // emitted `v22 = (NtsValue)v10` -- *used type 'NtsValue' where
        // arithmetic or pointer type is required*, from clang, on a program
        // every pass before it called well typed.
        //
        // `o?.m()` is the shape: the optional call's merge parameter is erased
        // because one arm is `undefined`, lowering types the call erased to
        // match, and this pass then narrows it to what `m` actually declares --
        // leaving an `f64` where the merge edge wants an `NtsValue`. An
        // ordinary optional method call on a class, wrong on C for as long as
        // this pass has narrowed returns.
        //
        // The two erasure directions are named rather than folded in with the
        // numeric one, because they are different operations on different
        // representations and only `Convert` is a cast.
        let kind = match (&declared, &produced) {
            (concrete, HirType::Erased) if *concrete != HirType::Erased => OpKind::Erase {
                value: call,
                absent: Absent::Impossible,
                slots: Absent::Impossible,
            },
            (HirType::Erased, concrete) if *concrete != HirType::Erased => OpKind::unerase(call),
            _ => OpKind::Convert(call),
        };
        func.values.push(Op {
            kind,
            ty: produced,
            origin,
        });
        func.values[call.0 as usize].ty = declared;
        for block in &mut func.blocks {
            if let Some(at) = block.ops.iter().position(|&v| v == call) {
                block.ops.insert(at + 1, narrowed);
                break;
            }
        }
        count += 1;
    }
    count
}

/// Make every jump hand a block parameter the type it declares.
///
/// A block parameter is where two paths agree about what a name holds, so a
/// mismatch is the two paths disagreeing. The conversion has to happen in the
/// *predecessor*, because that is the only place both the value and the branch
/// exist -- a phi's incoming value must be available in the block it comes
/// from, which is a rule about LLVM and a rule about meaning.
///
/// `specialize` already unions a parameter with every argument feeding it, so
/// what reaches here is the few that union could not settle: three across the
/// whole example corpus, all of them an `i32` arriving where an `f64` was
/// declared.
fn reconcile_edges(func: &mut Func) -> usize {
    let mut blocks = std::mem::take(&mut func.blocks);
    let mut count = 0;
    let wanted: Vec<Vec<HirType>> = blocks
        .iter()
        .map(|block| {
            block
                .params
                .iter()
                .map(|param| func.values[param.0 as usize].ty.clone())
                .collect()
        })
        .collect();
    for block in &mut blocks {
        let mut rewritten = std::mem::take(&mut block.ops);
        let mut fit = |func: &mut Func, target: super::BlockId, args: &mut Vec<ValueId>| {
            for (at, arg) in args.iter_mut().enumerate() {
                let Some(want) = wanted[target.0 as usize].get(at) else {
                    continue;
                };
                *arg = convert(func, &mut rewritten, &mut count, *arg, want);
            }
        };
        let mut terminator =
            std::mem::replace(&mut block.terminator, super::Terminator::Unreachable);
        match &mut terminator {
            super::Terminator::Jump { target, args } => fit(func, *target, args),
            super::Terminator::Branch {
                then_target,
                then_args,
                else_target,
                else_args,
                ..
            } => {
                fit(func, *then_target, then_args);
                fit(func, *else_target, else_args);
            }
            _ => {}
        }
        block.terminator = terminator;
        block.ops = rewritten;
    }

    func.blocks = blocks;
    count
}

/// What a call argument has to become, if anything, for its parameter.
///
/// Three rules and a deliberate absence.
///
/// An integer parameter takes the integer: `hir::signatures` may have narrowed
/// it, in which case the argument converts to *that* rather than being widened
/// back to a double, and it is sound to do so because that narrowing was
/// decided from the facts at this very call.
///
/// **A reference into an erased parameter erases.** `convert` already knows how
/// -- it emits `Erase` rather than a cast, because `(NtsValue)p` is not C -- and
/// nothing reached it for an argument, because the integer rule was the only one
/// that looked at the target at all. The C backend casts the *function pointer*
/// of a virtual call and leaves the arguments alone, so an `NtsString *` went
/// where a sixteen-byte struct belongs and clang was the only objection.
///
/// An integer argument widens to a double for everything else, because that is
/// the ABI a declaration promises. A managed reference crosses as itself: it has
/// one representation, and coercing it to a double would be a cast from a
/// pointer rather than a conversion.
///
/// **Unerasing is not here.** An argument that is already erased, whose callee
/// wants something concrete, is the mirror of the second rule and nothing has
/// produced one that is not a signature this pass narrowed itself. A rule with
/// no case behind it is a guess about which mismatches are safe, which is
/// `verify::compatible`'s own standing argument borrowed one layer down.
fn argument_conversion(func: &Func, arg: ValueId, target: Option<&HirType>) -> Option<HirType> {
    let found = &func.values[arg.0 as usize].ty;
    match target {
        Some(ty @ HirType::Int { .. }) => Some(ty.clone()),
        Some(ty @ HirType::Erased) if *found != HirType::Erased => Some(ty.clone()),
        _ if matches!(found, HirType::Int { .. }) => Some(HirType::NUMBER),
        _ => None,
    }
}

#[expect(clippy::too_many_lines, reason = "over 100 lines once formatted")]
fn insert_conversions(
    func: &mut Func,
    analysis: &Analysis,
    expected: &super::signatures::Expected,
) -> usize {
    let mut blocks = std::mem::take(&mut func.blocks);
    let return_type = func.return_type.clone();
    let mut count = 0;

    for block in &mut blocks {
        let mut rewritten = Vec::with_capacity(block.ops.len());

        for &value in &block.ops {
            let mut coerce = |func: &mut Func, operand: ValueId, wanted: &HirType| {
                convert(func, &mut rewritten, &mut count, operand, wanted)
            };

            let kind = func.values[value.0 as usize].kind.clone();
            let ty = func.values[value.0 as usize].ty.clone();
            let updated = match kind {
                // An operand that is not a number is left exactly as it is.
                // `comparison_type` falls back to comparing in doubles, on the
                // argument that every integer this pass produces is exact as an
                // `f64` -- which is sound for numbers and false for anything
                // else. The conversion it asked for emitted `(double)v` on a
                // sixteen-byte struct: uncompilable C, from `x === 5` on a
                // `number | undefined`, in a function the lowering called
                // complete.
                //
                // That guard was written for the erased case alone, and the
                // same fallback then emitted `(double)v3` on a *pointer*.
                // `candidate === entry` where `MemoryEntry extends
                // HttpCacheEntry` is where it turned up -- the plainest linear
                // scan there is -- and it only needed the two sides to be
                // spelled differently, which a subtype and its base always are.
                //
                // Written as "both are numbers" rather than a list of what is
                // not, because the list is what went stale: a bool, a string, a
                // bigint and an object all reach here and none of them is an
                // `f64`. The two sides that *are* numbers still unify, which is
                // the whole of what this fallback was for.
                OpKind::Binary { op: bin, lhs, rhs }
                    if bin.is_comparison()
                        && !(compares_as_a_number(func, lhs)
                            && compares_as_a_number(func, rhs)) =>
                {
                    None
                }
                OpKind::Binary { op: bin, lhs, rhs } if bin.is_comparison() => {
                    // A comparison's operands must agree with each other rather
                    // than with its result, which is a bool either way.
                    let wanted = comparison_type(func, analysis, lhs, rhs);
                    let lhs = coerce(func, lhs, &wanted);
                    let rhs = coerce(func, rhs, &wanted);
                    Some(OpKind::Binary { op: bin, lhs, rhs })
                }
                OpKind::Binary { op: bin, lhs, rhs } => {
                    let lhs = coerce(func, lhs, &ty);
                    let rhs = coerce(func, rhs, &ty);
                    Some(OpKind::Binary { op: bin, lhs, rhs })
                }
                // A converting operation's operand must be left exactly as it
                // is. These *are* the conversion, and coercing the input first
                // changes the answer: `floor(-3.7)` is `-4`, while truncating
                // `-3.7` to an integer first gives `-3` and then floors to `-3`.
                // For `ToInt32` the same coercion is undefined behaviour
                // outright, on precisely the values it exists to handle. For
                // `Truthy` it is `(bool)x`, which calls NaN true.
                OpKind::Unary {
                    op:
                        op @ (UnOp::ToInt32
                        | UnOp::ToUint32
                        | UnOp::Floor
                        | UnOp::Ceil
                        | UnOp::Trunc
                        | UnOp::Round
                        | UnOp::Abs
                        | UnOp::Truthy),
                    operand,
                } => Some(OpKind::Unary { op, operand }),
                OpKind::Unary { op, operand } => {
                    let operand = coerce(func, operand, &ty);
                    Some(OpKind::Unary { op, operand })
                }
                OpKind::Call {
                    callee,
                    args,
                    frame,
                } => {
                    // What the callee says it takes. `hir::signatures` may have
                    // narrowed a parameter to an integer, in which case the
                    // argument is converted to *that* rather than widened back
                    // to a double -- and it is sound to do so, because that
                    // narrowing was decided from the facts at this very call.
                    //
                    // A callee this compilation does not define takes a
                    // `number` as a double, because that is the ABI a
                    // declaration promises. A managed reference crosses as
                    // itself either way: it has one representation, and
                    // coercing it to a double would be a cast from a pointer
                    // rather than a conversion.
                    // **A virtual callee too, and it had no entry at all.**
                    // `Callee::Virtual` names the method the slot declares --
                    // the same kind of name `Direct` carries and the same key
                    // into `Expected` -- so the only reason its signature was
                    // not consulted is that nothing asked. A call whose
                    // arguments were coerced at lowering to the signature the
                    // *checker* resolved then dispatched through a slot the
                    // *declaring class* spells, and where an interface narrows
                    // a parameter the two differ.
                    //
                    // This is the layer that can fix it and lowering is not:
                    // `unerase` and `specialize` narrow parameters after
                    // lowering, so the declaration is not the final signature
                    // and `Expected` is.
                    let wanted = match &callee {
                        Callee::Direct(name) | Callee::Virtual { declared: name, .. } => {
                            expected.get(name)
                        }
                        // A call through a typed signature, whose entry
                        // `signatures` may have narrowed with every closure
                        // under it: the receiver's type names which.
                        Callee::Closure { slot } => args.first().and_then(|receiver| {
                            match &func.values[receiver.0 as usize].ty {
                                HirType::Managed(super::ManagedType::Object(ty)) => {
                                    expected.of_slot(*ty, *slot)
                                }
                                _ => None,
                            }
                        }),
                        _ => None,
                    };
                    // **A callee whose arguments are converted exactly is not
                    // widened first.** Widening an integer to a double and
                    // converting it back is two derivations of one type, and
                    // the one through a double rounds a 64-bit value to 53
                    // bits. That covers a foreign callee, whose parameters are
                    // C's and which `specialize` converts to exactly (a `GType`
                    // passed straight from `gtk_label_get_type()` was the first
                    // case), and a runtime helper `hir::runtime` declares,
                    // which `runtime_arguments` converts to exactly (the second:
                    // a COM helper's IID word `0x11E4245BFBC4DD2B` arrived as
                    // `...DD00`, and Windows answered E_NOINTERFACE for a
                    // factory that exists). A helper the table does not
                    // declare has no exact type to convert to, and still takes
                    // a `number` as a double.
                    let native = match &callee {
                        Callee::Native(_) => true,
                        Callee::External(name) => super::runtime::parameters(name).is_some(),
                        _ => false,
                    };
                    let args = args
                        .into_iter()
                        .enumerate()
                        .map(|(at, arg)| {
                            let target = wanted.and_then(|params| params.get(at));
                            if native {
                                return arg;
                            }
                            match argument_conversion(func, arg, target) {
                                Some(ty) => coerce(func, arg, &ty),
                                None => arg,
                            }
                        })
                        .collect();
                    Some(OpKind::Call {
                        callee,
                        args,
                        frame,
                    })
                }
                OpKind::Return(Some(operand)) => {
                    let operand = coerce(func, operand, &return_type);
                    Some(OpKind::Return(Some(operand)))
                }
                _ => None,
            };
            if let Some(updated) = updated {
                func.values[value.0 as usize].kind = updated;
            }
            rewritten.push(value);
        }

        // The terminator's operands are evaluated in this block, so anything it
        // needs converting belongs at the end of it.
        if let super::Terminator::Return(Some(operand)) = block.terminator {
            let converted = convert(func, &mut rewritten, &mut count, operand, &return_type);
            block.terminator = super::Terminator::Return(Some(converted));
        }

        block.ops = rewritten;
    }

    func.blocks = blocks;
    count
}

/// Whether a comparison operand is a number, and so has a width to unify.
///
/// A `bigint` is not one. It is exact and 128 bits wide, so narrowing it to an
/// `f64` to meet the other side would lose most of it -- and the checker will
/// not let it meet a `number` anyway, so the pair is always two bigints, which
/// already agree.
fn compares_as_a_number(func: &Func, value: ValueId) -> bool {
    matches!(
        func.values[value.0 as usize].ty,
        HirType::Float { .. } | HirType::Int { .. }
    )
}

/// The least and greatest whole number an integer type holds, no further than
/// a double counts exactly.
fn whole_numbers_of(bits: u8, signed: bool) -> (f64, f64) {
    let past = 2_f64.powi(i32::from(bits) - i32::from(signed));
    let least = if signed { -past } else { 0.0 };
    (
        least.max(facts::SAFE_MIN),
        (past - 1.0).min(facts::SAFE_MAX),
    )
}

/// The type two operands of a comparison should be brought to.
///
/// Preferring the integer side when the other is *provably* integral matters
/// more than it looks. `for (i = 0; i < limit; i++)` with `limit: 100` compares
/// an `int32` against a `double` every iteration; converting the counter costs
/// a conversion per iteration, while converting the bound costs one that never
/// changes and that the C compiler lifts out of the loop.
fn comparison_type(func: &Func, analysis: &Analysis, lhs: ValueId, rhs: ValueId) -> HirType {
    let left = func.values[lhs.0 as usize].ty.clone();
    let right = func.values[rhs.0 as usize].ty.clone();
    if left == right {
        return left;
    }

    // Narrowing the other side is only allowed if it is provably a whole number
    // already inside that integer's range — otherwise the conversion would
    // change which values compare equal.
    // An unsigned type holds no negative: `-1` brought to a `u32` is
    // 4294967295, and equal to it.
    let fits = |value: ValueId, target: &HirType| match target {
        HirType::Int { bits, signed } => {
            let (least, greatest) = whole_numbers_of(*bits, *signed);
            analysis.is_integral_within(value, least, greatest)
        }
        _ => false,
    };

    // **A constant meets the other side**, whichever that is: converting a
    // constant makes a constant (`convert`), while converting the other side
    // is an instruction at every evaluation. A double compared with `0` is
    // compared in doubles against `0.0`, not truncated to meet an integer
    // `0`. With a constant's type decided use by use, preferring the integer
    // side put that truncation in `node-utf8`'s decoder, 7 comparisons, +1.2%
    // on Wasm.
    for (constant, other, other_type) in [(rhs, lhs, &left), (lhs, rhs, &right)] {
        if is_constant(func, constant)
            && !is_constant(func, other)
            && (matches!(other_type, HirType::Float { .. }) || fits(constant, other_type))
        {
            return other_type.clone();
        }
    }
    if matches!(left, HirType::Int { .. }) && fits(rhs, &left) {
        return left;
    }
    if matches!(right, HirType::Int { .. }) && fits(lhs, &right) {
        return right;
    }

    // Otherwise compare in doubles. It is the only choice that cannot be wrong:
    // every integer this pass produces is inside 2^53 and so is exact as an
    // `f64`, while narrowing the other side would not be.
    HirType::NUMBER
}

/// The classes whose integer type can be unsigned.
///
/// # Why it is worth asking, and why only there
///
/// Division and remainder. C's signed forms have to correct for the sign of the
/// dividend, which costs a multiply and two shifts more than the unsigned form
/// — measured at **1.88x** on the `bytes` inner loop, which is two `% 65521`
/// per byte.
///
/// Nothing else is faster unsigned, and a loop counter is *slower*: signed
/// overflow is undefined in C, which is what lets the compiler assume an
/// induction variable never wraps and transform the loop on that basis.
/// Unsigned wraparound is defined, so the same loop has to be preserved as
/// written. `awfy-sieve` has no remainder in it, went unsigned because its
/// bound is a known 5000 and every index is non-negative, and got **26%
/// slower** for it.
///
/// So a class has to contain the operation that pays. The operands are coerced
/// to the operation's type, so making the remainder's own class unsigned is
/// enough to get the unsigned instruction; whatever feeds it keeps its own type
/// and pays one cast, which is what specialization does everywhere else.
///
/// # What has to be true
///
/// Every value in the class non-negative, which is what makes the unsigned
/// reading of its bits the same number.
///
/// And, wherever an operator *interprets* the sign bit, both of its operands
/// non-negative. That is not a refinement of the first rule, it is the whole
/// correctness argument: the operands are coerced to the *operation's* type, so
/// making an operation unsigned can put an unsigned cast on a value from
/// outside the class entirely.
///
/// Leaving that at division cost `for (let i = 0; i < n; i++)` its loop. The
/// counter's class is non-negative; `n` is a parameter and deliberately not
/// joined to it, so it is not in the class and not consulted; and `i < n` with
/// `n` of -1 read as `4294967295` runs four billion times instead of none. The
/// unary case is `Math.abs`, which emits `x < 0 ? -x : x` — with `x` unsigned
/// the test cannot be true, and `Math.abs(-32768)` came back as 4294934528. Its
/// result is legitimately non-negative, which is exactly why its class was
/// eligible and its operand must not have been.
///
/// The operators that do not interpret the sign need no check: `+`, `-`, `*`,
/// `&`, `|`, `^` and `<<` are bit-identical either way, and their result
/// landing in range is exactly the condition under which two's-complement
/// wraparound gives the right answer. `==` and `!=` are bit-identical too and
/// are checked anyway, because they arrive through `is_comparison` and telling
/// them apart would buy nothing.
fn unsigned_classes(
    func: &Func,
    analysis: &Analysis,
    classes: &mut Classes,
    count: usize,
) -> FxHashSet<u32> {
    let non_negative = |value: ValueId| {
        let facts = analysis.get(value);
        !facts.is_bottom() && !facts.maybe_nan && facts.lo >= 0.0 && facts.hi <= facts::U32_MAX
    };

    let mut unsigned: FxHashSet<u32> = FxHashSet::default();
    let mut rejected: FxHashSet<u32> = FxHashSet::default();
    let mut pays: FxHashSet<u32> = FxHashSet::default();
    for index in 0..count {
        let value = ValueId(u32::try_from(index).unwrap_or(0));
        let root = classes.find(value.0);
        if non_negative(value) {
            unsigned.insert(root);
        } else {
            rejected.insert(root);
        }
        // `Math.abs` is the unary case, and the one that reads most like a
        // no-op until it is wrong: it emits `x < 0 ? -x : x`, and with `x`
        // unsigned the test cannot be true. `Math.abs(-32768)` came back as
        // 4294934528. Its *result* is legitimately non-negative, which is
        // exactly why its class was eligible and its operand must not be.
        if let OpKind::Unary {
            op: UnOp::Abs | UnOp::Neg,
            operand,
        } = &func.values[index].kind
            && !non_negative(*operand)
        {
            rejected.insert(root);
            rejected.insert(classes.find(operand.0));
        }
        // `>>>` is unsigned by definition and `<<` is bit-identical, so the
        // sign-sensitive shift is only `>>`.
        if matches!(
            func.values[index].kind,
            OpKind::Binary {
                op: BinOp::Div | BinOp::Rem,
                ..
            }
        ) {
            pays.insert(root);
        }
        if let OpKind::Binary { op, lhs, rhs } = &func.values[index].kind
            && (op.is_comparison()
                || matches!(
                    op,
                    BinOp::Div | BinOp::Rem | BinOp::Shr | BinOp::Min | BinOp::Max
                ))
            && !(non_negative(*lhs) && non_negative(*rhs))
        {
            // All three, because the operands are coerced to the operation's
            // type: leaving either operand's class unsigned would put the cast
            // on the value that cannot survive one.
            rejected.insert(root);
            rejected.insert(classes.find(lhs.0));
            rejected.insert(classes.find(rhs.0));
        }
    }
    unsigned.retain(|root| pays.contains(root) && !rejected.contains(root));
    unsigned
}

/// Whether an integer of `bits` bits, `signed` or not, holds `value`.
fn integer_holds(value: i128, bits: u8, signed: bool) -> bool {
    let bits = u32::from(bits);
    if bits >= 128 {
        return true;
    }
    if signed {
        let half = 1i128 << (bits - 1);
        (-half..half).contains(&value)
    } else {
        (0..(1i128 << bits)).contains(&value)
    }
}

/// Whether `value` is a numeric constant, which a comparison can have at
/// whatever type it compares in.
fn is_constant(func: &Func, value: ValueId) -> bool {
    matches!(
        func.values[value.0 as usize].kind,
        OpKind::ConstFloat(_) | OpKind::ConstInt(_)
    )
}

/// A value of the wanted type, converting if it is not already.
///
/// From a `double` to an integer it is exact, as every `Convert` is: an
/// integer is wanted only where this pass gave a parameter, a field, a result
/// or an operand that type, which it does when every value reaching it is
/// proved integral and in range. A number that is only in range is truncated
/// by `UnOp::Trunc` instead.
fn convert(
    func: &mut Func,
    ops: &mut Vec<ValueId>,
    count: &mut usize,
    operand: ValueId,
    wanted: &HirType,
) -> ValueId {
    if func.values[operand.0 as usize].ty == *wanted {
        return operand;
    }
    // A managed reference has one representation, so between two of them there
    // is nothing to convert: a pointer to a derived object *is* a pointer to
    // its base, which is what base-first layout is for. Manufacturing a value
    // for the upcast would give one object two SSA names, and every pass that
    // follows a reference -- escape analysis, reference counting, liveness --
    // would see two objects where there is one. Escape analysis is where that
    // showed: a returned closure looked frame-local, because what the return
    // read was the conversion rather than the allocation.
    //
    // The backend spells the cast at the point of use, which it has to do for
    // call arguments anyway.
    if func.values[operand.0 as usize].ty.is_managed() && wanted.is_managed() {
        return operand;
    }
    // **A reference where a width is wanted is not a conversion either**, and
    // repairing it here is what hid it.
    //
    // `(new C() as unknown as number) * 2` reaches the lowering as
    // `mul %0, %1 : f64` with `%0` a `managed<obj#1>` --- already ill-typed, and
    // `check_operands` has had a rule against exactly that since it was written.
    // The rule never fired, because this function ran first: a managed value
    // where an `f64` was wanted fell past every arm below to `_ => Convert`, the
    // operands then agreed at `f64`, and the verifier was correct about a
    // program the lowering had not produced. What reached the backend was
    // `v3 = (double)v0;` --- `error: pointer cannot be cast to type 'double'`,
    // from clang, with no source location and nothing naming the construct.
    //
    // The arm below says this in its own words one case over, for the erased
    // boundary: "a `Convert` is emitted as a C cast ... neither of which is C".
    // The managed boundary is the same sentence and fell past it.
    //
    // Left ill-typed on purpose. There is nothing to convert *to* --- a pointer
    // is not a number and no cast makes it one --- so the honest thing is to
    // leave the mismatch standing and let `check_operands` report it against the
    // operator, which is a diagnostic naming a construct instead of a C error
    // naming a temporary.
    //
    // A native pointer is deliberately not caught: `is_managed` is false for one,
    // so a pointer-to-integer conversion is scalar-to-scalar here and keeps its
    // cast, which is what `Ptr` arithmetic is.
    let have = func.values[operand.0 as usize].ty.clone();
    if have != HirType::Erased
        && *wanted != HirType::Erased
        && have.is_managed() != wanted.is_managed()
    {
        return operand;
    }
    let origin = func.values[operand.0 as usize].origin.clone();

    // Converting a constant is a constant. Without this the emitted code says
    // `v7 = 1.0; v10 = (int32_t)v7;` where it means `1` — which any C compiler
    // folds, but which makes the output harder to read than the thing it
    // describes.
    let kind = match (&func.values[operand.0 as usize].kind, wanted) {
        (OpKind::ConstFloat(value), HirType::Int { .. }) =>
        {
            #[allow(clippy::cast_possible_truncation)]
            OpKind::ConstInt(*value as i128)
        }
        // An integer constant at another integer type, where its value is one
        // of that type's: a constant again rather than a `convert`, which
        // left `const 0 : i32` beside a `convert : u32` and the Wasm emitter
        // holding both operands of the comparison in locals. A value the
        // wanted type cannot hold keeps the `convert`, whose meaning a
        // backend owns.
        (OpKind::ConstInt(value), HirType::Int { bits, signed })
            if integer_holds(*value, *bits, *signed) =>
        {
            OpKind::ConstInt(*value)
        }
        // Only to a double: every backend spells a float constant as one, and
        // a narrower float is reached through a `Convert` as it always was.
        #[allow(clippy::cast_precision_loss)]
        (OpKind::ConstInt(value), HirType::Float { bits: 64 }) => OpKind::ConstFloat(*value as f64),
        // Crossing the erased boundary is not a coercion, and a `Convert` is
        // emitted as a C cast -- `(double)v` on a sixteen-byte struct, and
        // `(NtsValue)v` on a double, neither of which is C. The IR already has
        // the two operations that mean this, and they know that the
        // representation is tag-beside-payload today and may be NaN-boxed
        // tomorrow.
        //
        // Reached wherever a width was asked for and the value had none: a
        // block edge whose parameter is erased, a field store, a call argument.
        // Five sites in `events`, five in `stream`, six in `fs`.
        _ if *wanted == HirType::Erased => OpKind::Erase {
            value: operand,
            absent: Absent::Impossible,
            slots: Absent::Impossible,
        },
        _ if func.values[operand.0 as usize].ty == HirType::Erased => OpKind::unerase(operand),
        _ => OpKind::Convert(operand),
    };

    *count += 1;
    push_op(func, ops, kind, wanted, &origin)
}

/// A new operation at the end of the block being rewritten.
fn push_op(
    func: &mut Func,
    ops: &mut Vec<ValueId>,
    kind: OpKind,
    ty: &HirType,
    origin: &nts_semantic_schema::Origin,
) -> ValueId {
    let id = ValueId(u32::try_from(func.values.len()).unwrap_or(u32::MAX));
    func.values.push(Op {
        kind,
        ty: ty.clone(),
        origin: origin.clone(),
    });
    ops.push(id);
    id
}

/// The two `i32`s a floating-point `%` is really over, when it is one.
///
/// Specialization narrows a remainder whose *result* is provably whole; what
/// it leaves is `rem f64 (convert a) (convert b)` with `a` and `b` already
/// `i32`, because the result can still be NaN (`b` may be zero) or `-0` (a
/// zero remainder of a negative dividend) and a reader can tell. The HIR keeps
/// that `rem` as it is, so [`facts::rem`] and `zero_sign` reason about it
/// unchanged, and a backend that does not ask here emits its floating-point
/// remainder and is still right.
///
/// A backend that does ask answers it from the integers, which is exact:
/// JavaScript's `%` and a truncated integer remainder agree on every pair of
/// whole operands but three ways, and each is a test rather than a division.
///
/// - `b == 0` answers NaN.
/// - `b == -1` answers a zero without dividing, because `i32::MIN % -1`
///   overflows the division: undefined in C and in LLVM's `srem`, and a trap
///   on x86. Dividing by 1 instead gives the same zero.
/// - a zero remainder of a negative dividend answers `-0`: `-5 % 5`.
///
/// That is one rule, and every backend spells it exactly so. `fmod` and the
/// JVM's `drem` answer the same values from floating point, an order of
/// magnitude slower: `event-state` makes six draws a call, one of these each.
#[must_use]
pub fn integral_remainder(func: &Func, op: &Op) -> Option<(ValueId, ValueId)> {
    const I32: HirType = HirType::Int {
        bits: 32,
        signed: true,
    };
    let OpKind::Binary {
        op: BinOp::Rem,
        lhs,
        rhs,
    } = op.kind
    else {
        return None;
    };
    if op.ty != HirType::NUMBER {
        return None;
    }
    let integer = |operand: ValueId| {
        let widened = func.value(operand);
        match widened.kind {
            OpKind::Convert(from)
                if widened.ty == HirType::NUMBER && func.value(from).ty == I32 =>
            {
                Some(from)
            }
            _ => None,
        }
    };
    Some((integer(lhs)?, integer(rhs)?))
}

impl BinOp {
    /// Whether this operator produces a bool rather than a number.
    #[must_use]
    pub const fn is_comparison(self) -> bool {
        matches!(
            self,
            Self::Lt | Self::Le | Self::Gt | Self::Ge | Self::Eq | Self::Ne
        )
    }
}

#[cfg(test)]
mod tests {
    use crate::hir::{
        Block, BlockId, Callee, Func, HirType, Op, OpKind, Param, Terminator, ValueId,
    };
    use nts_diagnostics::{Location, SourceId, Span};
    use nts_semantic_schema::Origin;

    const U64: HirType = HirType::Int {
        bits: 64,
        signed: false,
    };

    fn op(kind: OpKind, ty: HirType) -> Op {
        Op {
            kind,
            ty,
            origin: Origin::source(Location {
                file: SourceId(0),
                span: Span::new(0, 1),
            }),
        }
    }

    const U32: HirType = HirType::Int {
        bits: 32,
        signed: false,
    };

    /// The types the one comparison in `values` is made at, once the function
    /// they are the whole of is specialized. The first is a parameter.
    fn compared_at(values: Vec<Op>) -> (HirType, HirType) {
        let origin = Origin::source(Location {
            file: SourceId(0),
            span: Span::new(0, 1),
        });
        let last = u32::try_from(values.len()).expect("a handful of values");
        let mut func = Func {
            name: "f".to_owned(),
            params: vec![Param {
                name: "n".to_owned(),
                ty: values[0].ty.clone(),
                origin: origin.clone(),
                known: crate::hir::facts::Facts::TOP,
                written: None,
                shape: crate::hir::ParamShape::Ordinary,
            }],
            return_type: HirType::Bool,
            values,
            blocks: vec![Block {
                params: Vec::new(),
                ops: (0..last).map(ValueId).collect(),
                terminator: Terminator::Return(Some(ValueId(last - 1))),
            }],
            origin,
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
        };
        let analysis = crate::hir::flow::analyze(&func);
        super::specialize(
            &mut func,
            &analysis,
            &crate::hir::signatures::Expected::default(),
        );
        let compared = func.values.iter().find_map(|op| match op.kind {
            OpKind::Binary { op, lhs, rhs } if op.is_comparison() => Some((lhs, rhs)),
            _ => None,
        });
        let (lhs, rhs) = compared.expect("the comparison stays");
        let ty = |value: ValueId| func.values[value.0 as usize].ty.clone();
        (ty(lhs), ty(rhs))
    }

    fn compare(op: crate::hir::BinOp, lhs: u32, rhs: u32) -> OpKind {
        OpKind::Binary {
            op,
            lhs: ValueId(lhs),
            rhs: ValueId(rhs),
        }
    }

    /// `new Array(-1)` compares `-1` with its `ToUint32`. Brought to a `u32`
    /// the two were equal, and the `RangeError` never thrown.
    #[test]
    fn a_negative_is_not_compared_as_an_unsigned_integer() {
        let equality = |constant: f64| {
            compared_at(vec![
                op(OpKind::Param(0), U32),
                op(OpKind::ConstFloat(constant), HirType::NUMBER),
                op(compare(crate::hir::BinOp::Eq, 1, 0), HirType::Bool),
            ])
        };
        assert_eq!(equality(-1.0), (HirType::NUMBER, HirType::NUMBER));
        assert_eq!(equality(7.0), (U32, U32));
    }

    /// `new Array(n - 1)` does so with a length nobody knows: the subtraction
    /// takes a width of its own, and not the type of the `ToUint32` it meets.
    #[test]
    fn a_value_that_may_be_negative_takes_no_unsigned_type_from_a_comparison() {
        let i32_ = HirType::Int {
            bits: 32,
            signed: true,
        };
        let less_one = compare(crate::hir::BinOp::Sub, 0, 1);
        let coerced = OpKind::Unary {
            op: crate::hir::UnOp::ToUint32,
            operand: ValueId(2),
        };
        let wide = HirType::Int {
            bits: 64,
            signed: true,
        };
        assert_eq!(
            compared_at(vec![
                op(OpKind::Param(0), i32_),
                op(OpKind::ConstFloat(1.0), HirType::NUMBER),
                op(less_one, HirType::NUMBER),
                op(coerced, U32),
                op(compare(crate::hir::BinOp::Ne, 2, 3), HirType::Bool),
            ]),
            (wide.clone(), wide)
        );
    }

    /// `n: u64 => helper(n, n, n)`, specialized: what the call's second
    /// argument is afterwards.
    fn second_argument_after_specialize(helper: &str) -> (OpKind, HirType) {
        let origin = Origin::source(Location {
            file: SourceId(0),
            span: Span::new(0, 1),
        });
        let n = ValueId(0);
        let call = OpKind::Call {
            callee: Callee::External(helper.to_owned()),
            args: vec![n, n, n],
            frame: None,
        };
        let mut func = Func {
            name: "f".to_owned(),
            params: vec![Param {
                name: "n".to_owned(),
                ty: U64,
                origin: origin.clone(),
                known: crate::hir::facts::Facts::TOP,
                written: None,
                shape: crate::hir::ParamShape::Ordinary,
            }],
            return_type: HirType::Void,
            values: vec![
                op(OpKind::Param(0), U64),
                op(
                    call,
                    HirType::NativePointer(crate::hir::native::Pointee::Void),
                ),
            ],
            blocks: vec![Block {
                params: Vec::new(),
                ops: vec![n, ValueId(1)],
                terminator: Terminator::Return(None),
            }],
            origin,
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
        };
        let analysis = crate::hir::flow::analyze(&func);
        super::specialize(
            &mut func,
            &analysis,
            &crate::hir::signatures::Expected::default(),
        );
        let call = func.blocks[0]
            .ops
            .iter()
            .map(|value| &func.values[value.0 as usize])
            .find(|op| matches!(op.kind, OpKind::Call { .. }));
        let Some(OpKind::Call { args, .. }) = call.map(|op| &op.kind) else {
            panic!("the call is gone")
        };
        let second = &func.values[args[1].0 as usize];
        (second.kind.clone(), second.ty.clone())
    }

    #[test]
    fn unreachable_phi_arrival_does_not_widen_a_reachable_integer_class() {
        let origin = Origin::source(Location {
            file: SourceId(0),
            span: Span::new(0, 1),
        });
        let float = HirType::Float { bits: 64 };
        let mut func = Func {
            name: "unreachable_phi_arrival".to_owned(),
            params: Vec::new(),
            return_type: float.clone(),
            values: vec![
                op(OpKind::ConstFloat(0.0), float.clone()),
                op(OpKind::ConstFloat(5.0), float.clone()),
                op(OpKind::BlockParam(0), float.clone()),
                op(OpKind::ConstFloat(1.0), float.clone()),
                op(
                    OpKind::Binary {
                        op: crate::hir::BinOp::Add,
                        lhs: ValueId(2),
                        rhs: ValueId(3),
                    },
                    float.clone(),
                ),
                op(
                    OpKind::Binary {
                        op: crate::hir::BinOp::Lt,
                        lhs: ValueId(2),
                        rhs: ValueId(1),
                    },
                    HirType::Bool,
                ),
                op(OpKind::BlockParam(0), float.clone()),
                op(OpKind::BlockParam(0), float.clone()),
            ],
            blocks: vec![
                Block {
                    params: Vec::new(),
                    ops: vec![ValueId(0), ValueId(1)],
                    terminator: Terminator::Jump {
                        target: BlockId(1),
                        args: vec![ValueId(0)],
                    },
                },
                Block {
                    params: vec![ValueId(2)],
                    ops: vec![ValueId(3), ValueId(4), ValueId(5)],
                    terminator: Terminator::Branch {
                        cond: ValueId(5),
                        then_target: BlockId(2),
                        then_args: vec![ValueId(2)],
                        else_target: BlockId(3),
                        else_args: vec![ValueId(2)],
                    },
                },
                Block {
                    params: vec![ValueId(6)],
                    ops: Vec::new(),
                    terminator: Terminator::Return(Some(ValueId(6))),
                },
                Block {
                    params: vec![ValueId(7)],
                    ops: Vec::new(),
                    terminator: Terminator::Return(Some(ValueId(7))),
                },
            ],
            origin,
            exported: false,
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
        };
        let analysis = crate::hir::flow::analyze(&func);
        assert!(analysis.get(ValueId(7)).is_bottom());

        super::specialize(
            &mut func,
            &analysis,
            &crate::hir::signatures::Expected::default(),
        );

        let integer = HirType::Int {
            bits: 32,
            signed: true,
        };
        assert_eq!(func.values[2].ty, integer);
        assert_eq!(func.values[4].ty, integer);
    }

    /// A unit the last bounds pass retyped to `i32` after specialization
    /// converted its call, passed to a program function's `number` parameter:
    /// `reconcile` converts the argument to the callee's final signature.
    #[test]
    fn reconcile_converts_a_program_callees_number_argument() {
        let origin = Origin::source(Location {
            file: SourceId(0),
            span: Span::new(0, 1),
        });
        let i32_ = HirType::Int {
            bits: 32,
            signed: true,
        };
        let param = |name: &str, ty: HirType| Param {
            name: name.to_owned(),
            ty,
            origin: origin.clone(),
            known: crate::hir::facts::Facts::TOP,
            written: None,
            shape: crate::hir::ParamShape::Ordinary,
        };
        let func = |name: &str, params: Vec<Param>, values: Vec<Op>| Func {
            name: name.to_owned(),
            params,
            return_type: HirType::Void,
            blocks: vec![Block {
                params: Vec::new(),
                ops: (0..u32::try_from(values.len()).unwrap_or(0))
                    .map(ValueId)
                    .collect(),
                terminator: Terminator::Return(None),
            }],
            values,
            origin: origin.clone(),
            exported: false,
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
        };
        let note = func(
            "note",
            vec![param("code", HirType::NUMBER)],
            vec![op(OpKind::Param(0), HirType::NUMBER)],
        );
        let scanner = func(
            "scan",
            vec![param("unit", i32_.clone())],
            vec![
                op(OpKind::Param(0), i32_),
                op(
                    OpKind::Call {
                        callee: Callee::Direct("note".to_owned()),
                        args: vec![ValueId(0)],
                        frame: None,
                    },
                    HirType::Void,
                ),
            ],
        );
        let mut program = crate::hir::Program {
            funcs: vec![note, scanner],
            ..crate::hir::Program::default()
        };
        crate::hir::reconcile(&mut program);
        let scan = &program.funcs[1];
        let call = scan.blocks[0]
            .ops
            .iter()
            .find_map(|value| match &scan.values[value.0 as usize].kind {
                OpKind::Call { args, .. } => Some(args[0]),
                _ => None,
            })
            .expect("the call stays");
        assert_eq!(scan.values[call.0 as usize].ty, HirType::NUMBER);
        assert_eq!(
            scan.values[call.0 as usize].kind,
            OpKind::Convert(ValueId(0))
        );
    }

    /// An `i32` compared with `1.5` and with `2^31`, each way round, and with
    /// a `u32`: what `reconcile_stores` leaves each comparison comparing.
    fn equalities_after_reconcile() -> Vec<(OpKind, OpKind)> {
        let origin = Origin::source(Location {
            file: SourceId(0),
            span: Span::new(0, 1),
        });
        let i32_ = HirType::Int {
            bits: 32,
            signed: true,
        };
        let u32_ = HirType::Int {
            bits: 32,
            signed: false,
        };
        let param = |name: &str, ty: HirType| Param {
            name: name.to_owned(),
            ty,
            origin: origin.clone(),
            known: crate::hir::facts::Facts::TOP,
            written: None,
            shape: crate::hir::ParamShape::Ordinary,
        };
        let (x, unsigned) = (ValueId(0), ValueId(1));
        let (half, past) = (ValueId(2), ValueId(3));
        let compare = |op: crate::hir::BinOp, lhs: ValueId, rhs: ValueId| {
            self::op(OpKind::Binary { op, lhs, rhs }, HirType::Bool)
        };
        let mut func = Func {
            name: "f".to_owned(),
            params: vec![param("x", i32_.clone()), param("unsigned", u32_.clone())],
            return_type: HirType::Void,
            values: vec![
                op(OpKind::Param(0), i32_),
                op(OpKind::Param(1), u32_),
                op(OpKind::ConstFloat(1.5), HirType::NUMBER),
                op(OpKind::ConstFloat(2_147_483_648.0), HirType::NUMBER),
                compare(crate::hir::BinOp::Eq, x, half),
                compare(crate::hir::BinOp::Ne, past, x),
                compare(crate::hir::BinOp::Eq, x, unsigned),
            ],
            blocks: vec![Block {
                params: Vec::new(),
                ops: (0..7).map(ValueId).collect(),
                terminator: Terminator::Return(None),
            }],
            origin,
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
        };
        super::reconcile_stores(
            &mut func,
            &[],
            &[],
            &rustc_hash::FxHashMap::default(),
            &super::super::signatures::Expected::default(),
        );
        func.blocks[0]
            .ops
            .iter()
            .filter_map(|value| match func.values[value.0 as usize].kind {
                OpKind::Binary { lhs, rhs, .. } => Some((
                    func.values[lhs.0 as usize].kind.clone(),
                    func.values[rhs.0 as usize].kind.clone(),
                )),
                _ => None,
            })
            .collect()
    }

    /// `==` between an integer and a double widens the integer and keeps the
    /// double: narrowing `1.5` to `1` would make `x === 1.5` true for 1, and
    /// `2^31` to an `i32` would wrap it to `-2^31`. Two integers of different
    /// signs are left alone.
    #[test]
    fn an_integer_compared_with_a_double_is_widened() {
        let widened = OpKind::Convert(ValueId(0));
        assert_eq!(
            equalities_after_reconcile(),
            vec![
                (widened.clone(), OpKind::ConstFloat(1.5)),
                (OpKind::ConstFloat(2_147_483_648.0), widened),
                (OpKind::Param(0), OpKind::Param(1)),
            ]
        );
    }

    /// `rem f64` over two values, each widened from a parameter of the given
    /// type, as a function: the remainder is `ValueId(4)`.
    fn remainder_over(lhs: &HirType, rhs: &HirType) -> Func {
        let origin = Origin::source(Location {
            file: SourceId(0),
            span: Span::new(0, 1),
        });
        let param = |name: &str, ty: HirType| Param {
            name: name.to_owned(),
            ty,
            origin: origin.clone(),
            known: crate::hir::facts::Facts::TOP,
            written: None,
            shape: crate::hir::ParamShape::Ordinary,
        };
        let widen = |from: u32, ty: &HirType| {
            if *ty == HirType::NUMBER {
                op(OpKind::Param(from), HirType::NUMBER)
            } else {
                op(OpKind::Convert(ValueId(from)), HirType::NUMBER)
            }
        };
        Func {
            name: "f".to_owned(),
            params: vec![param("a", lhs.clone()), param("b", rhs.clone())],
            return_type: HirType::NUMBER,
            values: vec![
                op(OpKind::Param(0), lhs.clone()),
                op(OpKind::Param(1), rhs.clone()),
                widen(0, lhs),
                widen(1, rhs),
                op(
                    OpKind::Binary {
                        op: crate::hir::BinOp::Rem,
                        lhs: ValueId(2),
                        rhs: ValueId(3),
                    },
                    HirType::NUMBER,
                ),
            ],
            blocks: vec![Block {
                params: Vec::new(),
                ops: (0..5).map(ValueId).collect(),
                terminator: Terminator::Return(Some(ValueId(4))),
            }],
            origin,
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

    /// A remainder over two widened `i32`s is the backends' integer form, and
    /// it answers with the integers themselves -- not their widenings, which
    /// a backend would only have to see through again. Each control differs
    /// in one operand: a `double`, and an unsigned `u32`, whose values above
    /// `i32::MAX` the signed rule would get wrong.
    #[test]
    fn a_remainder_of_two_widened_integers_is_integral() {
        const I32: HirType = HirType::Int {
            bits: 32,
            signed: true,
        };
        const U32: HirType = HirType::Int {
            bits: 32,
            signed: false,
        };
        let both = remainder_over(&I32, &I32);
        assert_eq!(
            super::integral_remainder(&both, &both.values[4]),
            Some((ValueId(0), ValueId(1)))
        );
        let float = remainder_over(&I32, &HirType::NUMBER);
        assert_eq!(super::integral_remainder(&float, &float.values[4]), None);
        let unsigned = remainder_over(&U32, &I32);
        assert_eq!(
            super::integral_remainder(&unsigned, &unsigned.values[4]),
            None
        );
    }

    /// A `u64` computed at run time -- here a parameter, whose value no fold
    /// can see -- reaches a runtime helper the table declares as `u64` as
    /// itself, not widened to a double and narrowed back: above 2^53 that
    /// rounds. The control is a helper the table does not declare, whose
    /// argument still widens, so the test can tell the two apart.
    #[test]
    fn a_declared_helper_takes_its_integer_exactly() {
        // The precondition, asserted rather than assumed: were `nts_com_query`
        // ever undeclared, both arms below would be the control and the test
        // would test nothing while passing.
        assert_eq!(
            crate::hir::runtime::parameters("nts_com_query")
                .and_then(|params| params.get(1).cloned().flatten()),
            Some(U64),
            "`nts_com_query` no longer declares a u64 second parameter; pick another declared helper"
        );
        assert!(
            crate::hir::runtime::parameters("nts_no_such_helper").is_none(),
            "the control helper is declared"
        );
        let (kind, ty) = second_argument_after_specialize("nts_com_query");
        assert_eq!(
            (kind, ty),
            (OpKind::Param(0), U64),
            "the declared helper's u64 argument was converted"
        );
        let (_, ty) = second_argument_after_specialize("nts_no_such_helper");
        assert_eq!(
            ty,
            HirType::NUMBER,
            "an undeclared helper's integer argument no longer widens"
        );
    }
}
