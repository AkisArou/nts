//! An erased value at its claimed source type needs a representation proof.
//!
//! TypeScript's method parameters are bivariant, so a `Map<string, number>`
//! is a `Map<string, unknown>`, and through that wider alias any value may
//! arrive. The table is tagged then (`tables::layout`), but a cursor read
//! through the narrow view used to unerase at the view's type unchecked, and
//! C printed a string's address as a double. A view's type argument is not a
//! licence: a read is narrowed only where every writer is proved to store the
//! narrow type (`docs/language/types.md#decisions`).
//!
//! An operator can also produce a different primitive through an erased
//! operand, such as a `BigInt` where the checker gives its result type as
//! `number`. Lowering uses [`Licence::RepresentationClaim`] for these results
//! and for cursor reads. The contents step
//! (`optimize_contents`) licenses each claim it can prove, before counting on
//! every backend:
//!
//! * **Proved:** the read's fact has only the claim's tag. The claim becomes
//!   the licensed unerase it always was, and the raw columns are unchanged.
//! * **Unproved:** the payload keeps its run-time type. Each use takes it by
//!   [`Use`], the rule `lower::claimed_reads` applies to an erased read the
//!   checker claims is a scalar:
//!   - an erasure takes the tagged value as it is. A conversion to a string
//!     is one: lowering converts a claim as the erased value it is
//!     (`lower::string_builtins`), with its printers' exception wiring and
//!     `ToString`'s symbol test where the conversion is implicit, and a proved
//!     claim's tag test and conversion fold back to the narrow ones here;
//!   - a numeric use reads a number, NaN for `undefined` and 0 for `null`; a
//!     comparison with a number reads NaN for both;
//!   - the narrow conversion to a string, which an array's element gets
//!     because it became a claim after lowering (`widened_arrays`), writes any
//!     primitive's text;
//!   - every other use needs the narrow representation, and its tag is
//!     tested just before that use, so a value nothing narrow uses never
//!     stops. A nullable pointer's claim also accepts the tag of its
//!     declared absence. A store into a slot is such a use, and stays one where
//!     `scalarize` made the slot a value ([`Licence::StoredClaim`]).
//!
//!   Any other tag stops by name, where it is used.
//!
//! `typeof` of a claimed read is the payload's tag (`lower_typeof`), not the
//! view's type, and a tag read of a cursor read the proof gives one tag
//! folds to that tag here, so a proved read's `typeof` is a constant again.
//!
//! [`unresolved`] is the prepared program's check that no claim is left, so
//! every `Unerase` a backend sees is licensed.

use super::{
    Absent, BinOp, Block, BlockId, Callee, Func, HirType, Licence, ManagedType, Op, OpKind,
    Program, Terminator, UnOp, ValueId, contents::Tags, memory::Contents, tags, verify,
};

/// What a claimed read's consumer does with it. One rule for the claims
/// lowering resolves from the checker's types (`lower::claimed_reads`) and
/// the claims this module resolves from the contents proof.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Use {
    /// Asks only whether it is there, from the tag.
    Asks,
    /// Applies `ToNumber` to it.
    Numeric,
    /// Compares it with a number.
    Equal,
    /// Writes its text (`String(v)`, a template's part), which every primitive
    /// has. An object's and a symbol's is the program's to give, or to throw
    /// for, and this conversion was planned to do neither.
    Text,
    /// Anything else, which needs the narrow representation itself.
    Other,
}

impl Use {
    /// What `null` reads as for this use of a value claimed to carry `tag`,
    /// where `undefined` reads as NaN; `None` where an absence is a value
    /// the use cannot take, and declines.
    pub(crate) fn null_reads_as(self, tag: u32) -> Option<f64> {
        match self {
            Self::Numeric if tag == tags::NUMBER => Some(0.0),
            Self::Equal if tag == tags::NUMBER => Some(f64::NAN),
            _ => None,
        }
    }
}

/// The named stop when an erased value read as `tag`'s kind carries another.
pub(crate) const fn declined(tag: u32) -> &'static str {
    match tag {
        tags::NUMBER => "an erased value read as a number, which it is not",
        tags::BOOLEAN => "an erased value read as a boolean, which it is not",
        tags::STRING => "an erased value read as a string, which it is not",
        tags::SYMBOL => "an erased value read as a symbol, which it is not",
        tags::BIGINT => "an erased value read as a bigint, which it is not",
        tags::FUNCTION => "an erased value read as a function, which it is not",
        _ => "an erased value read as an object, which it is not",
    }
}

/// The tag a cursor read at `ty` claims, where that tag is the whole of what
/// decides the representation's payload. `None` for an erased element, which
/// is no claim, and for a host handle, whose unerase tests its family itself.
#[must_use]
pub(crate) fn claimed_tag(ty: &HirType) -> Option<u32> {
    match ty {
        HirType::Float { .. } => Some(tags::NUMBER),
        HirType::Bool => Some(tags::BOOLEAN),
        HirType::BigInt => Some(tags::BIGINT),
        HirType::Managed(managed) => Some(tags::of_reference(managed)),
        _ => None,
    }
}

/// The tags a value claimed to carry `tag` may hold for its representation
/// to be the claimed one. A reference with a header is one representation
/// whatever `typeof` says of it: a function type's own layout (a signature's)
/// is typed as an object and holds a closure, so the two tags are one claim.
/// Which class the header names is not a tag's question.
pub(crate) fn accepted(tag: u32) -> &'static [u32] {
    match tag {
        tags::OBJECT | tags::FUNCTION => &[tags::OBJECT, tags::FUNCTION],
        tags::NUMBER => &[tags::NUMBER],
        tags::BOOLEAN => &[tags::BOOLEAN],
        tags::STRING => &[tags::STRING],
        tags::SYMBOL => &[tags::SYMBOL],
        tags::BIGINT => &[tags::BIGINT],
        _ => &[],
    }
}

/// [`accepted`] as the contents proof spells it.
fn accepted_tags(tag: u32) -> Option<Tags> {
    let mut union: Option<Tags> = None;
    for &accepts in accepted(tag) {
        let tags = Tags::from_runtime(accepts)?;
        union = Some(union.map_or(tags, |union| union.union(tags)));
    }
    union
}

/// Whether the proof's fact for a claim's read licenses the claim at `ty`:
/// the read has only the claimed tag. One rule for [`Plan::of`] and the
/// contents proof, which models what an unproved claim's erasure becomes.
pub(crate) fn licensed(ty: &HirType, read: &super::contents::ValueFact) -> bool {
    claimed_tag(ty)
        .and_then(accepted_tags)
        .is_some_and(|tags| read.has_only(tags))
}

/// The cursor read `value` claims, where `value` is a claim still to resolve.
#[must_use]
pub(crate) fn claimed_read(func: &Func, value: ValueId) -> Option<ValueId> {
    match func.value(value).kind {
        OpKind::Unerase {
            value: read,
            licence: Licence::RepresentationClaim { .. } | Licence::StoredClaim { .. },
            ..
        } => Some(read),
        _ => None,
    }
}

/// Whether `op` is a claim still to resolve.
#[must_use]
pub(crate) const fn is_claim(op: &OpKind) -> bool {
    matches!(
        op,
        OpKind::Unerase {
            licence: Licence::RepresentationClaim { .. } | Licence::StoredClaim { .. },
            ..
        }
    )
}

/// Each function's claims, decided against the proof before anything
/// rewrites the program.
#[derive(Default)]
pub(super) struct Plan {
    functions: Vec<(usize, Vec<Decision>)>,
    /// Each function's tag reads of a collection read the proof gives one
    /// tag, with that tag.
    tag_reads: Vec<(usize, Vec<(ValueId, u32)>)>,
}

struct Decision {
    claim: ValueId,
    proved: bool,
}

impl Plan {
    /// Every live claim, proved where the read's fact has only the claim's
    /// tag. Without a proof nothing is proved.
    pub(super) fn of(program: &Program, contents: Option<&Contents<'_>>) -> Self {
        let mut functions = Vec::new();
        let mut tag_reads = Vec::new();
        for (index, func) in program.funcs.iter().enumerate() {
            let decisions: Vec<_> = func
                .blocks
                .iter()
                .flat_map(|block| &block.ops)
                .filter(|&&id| is_claim(&func.value(id).kind))
                .map(|&claim| {
                    let op = func.value(claim);
                    let OpKind::Unerase { value: read, .. } = op.kind else {
                        unreachable!("a claim is an unerase")
                    };
                    let proved = contents
                        .and_then(|contents| contents.read(index, read))
                        .is_some_and(|fact| licensed(&op.ty, &fact));
                    Decision { claim, proved }
                })
                .collect();
            if !decisions.is_empty() {
                functions.push((index, decisions));
            }
            let reads: Vec<_> = contents
                .map(|contents| {
                    func.blocks
                        .iter()
                        .flat_map(|block| &block.ops)
                        .filter_map(|&id| match func.value(id).kind {
                            OpKind::TagOf { value } if reads_a_cursor(func, value) => contents
                                .read(index, value)
                                .and_then(|fact| one_tag(&fact))
                                .map(|tag| (id, tag)),
                            _ => None,
                        })
                        .collect()
                })
                .unwrap_or_default();
            if !reads.is_empty() {
                tag_reads.push((index, reads));
            }
        }
        Self {
            functions,
            tag_reads,
        }
    }

    /// Licence the proved claims, and fold what lowering converted of each
    /// as an erased value back to its narrow form. Before the rewrites that
    /// replace a licensed read (`tables::NativeLayouts`), which carry these
    /// folds to the raw read with every other use.
    pub(super) fn license(&self, program: &mut Program, native_fragments: bool) -> Report {
        let mut report = Report::default();
        for (index, decisions) in &self.functions {
            let func = &mut program.funcs[*index];
            let mut folded_conversion = false;
            for decision in decisions.iter().filter(|decision| decision.proved) {
                if let OpKind::Unerase { licence, .. } =
                    &mut func.values[decision.claim.0 as usize].kind
                {
                    *licence = Licence::Proved;
                }
                let (folded, conversion) = proved(func, decision.claim, native_fragments);
                report.folded += folded;
                folded_conversion |= conversion;
                report.proved += 1;
            }
            if folded_conversion {
                simplify_conversions(func);
            }
        }
        report
    }

    /// Give every unproved claim's uses the payload as it is, and answer the
    /// tag reads the proof gives one tag. Last, and before counting, which
    /// sees the new uses.
    pub(super) fn apply(self, program: &mut Program) -> Report {
        let mut report = Report::default();
        for (index, decisions) in self.functions {
            let func = &mut program.funcs[index];
            let mut uncovered = false;
            for decision in decisions.into_iter().filter(|decision| !decision.proved) {
                if let Some(value) = recovered_scalar(func, decision.claim) {
                    replace_uses(func, decision.claim, value);
                    uncovered = true;
                    report.proved += 1;
                } else {
                    unproved(func, decision.claim);
                    report.unproved += 1;
                }
            }
            if uncovered {
                simplify_conversions(func);
            }
        }
        for (index, reads) in self.tag_reads {
            answer_tags(&mut program.funcs[index], &reads);
        }
        report
    }
}

/// Whether `value` is a `Map` or `Set` cursor's read: what a claim reads,
/// and what lowering asks `typeof` of in its place.
pub(crate) fn reads_a_cursor(func: &Func, value: ValueId) -> bool {
    matches!(
        &func.value(value).kind,
        OpKind::Call {
            callee: Callee::External(helper),
            ..
        } if matches!(helper.as_str(), "nts_map_key_at" | "nts_map_value_at")
    )
}

/// The one run-time tag `fact` allows, where it allows exactly one that
/// `typeof` spells.
fn one_tag(fact: &super::contents::ValueFact) -> Option<u32> {
    [
        tags::UNDEFINED,
        tags::BOOLEAN,
        tags::NUMBER,
        tags::STRING,
        tags::FUNCTION,
        tags::SYMBOL,
        tags::OBJECT,
        tags::NULL,
        tags::BIGINT,
    ]
    .into_iter()
    .find(|&tag| Tags::from_runtime(tag).is_some_and(|only| fact.has_only(only)))
}

/// A tag read of a cursor read the proof gives one tag is that tag, and
/// `typeof`'s spelling of it is a constant.
///
/// Lowering answers `typeof` of a claimed read from the payload's tag
/// (`lower_typeof`), since a view's type is no answer until the proof is.
/// Where the proof gives the read one tag, this is the constant lowering
/// would have folded, whether or not the claim itself is still live.
fn answer_tags(func: &mut Func, reads: &[(ValueId, u32)]) {
    let tag_of = |func: &Func, value: ValueId| {
        let value = match func.value(value).kind {
            OpKind::Convert(inner) => inner,
            _ => value,
        };
        reads
            .iter()
            .find(|&&(read, _)| read == value)
            .map(|&(_, tag)| tag)
    };
    // The spellings first, each finding its tag read by what it still is.
    for index in 0..func.values.len() {
        if let OpKind::Call {
            callee: Callee::External(helper),
            args,
            ..
        } = &func.values[index].kind
            && helper == "nts_tag_name"
            && let &[arg] = args.as_slice()
            && let Some(spelling) = tag_of(func, arg).and_then(tags::spelling)
        {
            func.values[index].kind = OpKind::ConstString(spelling.to_owned().into());
        }
    }
    for &(read, tag) in reads {
        func.values[read.0 as usize].kind = OpKind::ConstInt(i128::from(tag));
    }
}

/// How many claims the proof licensed and how many kept their payload.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Report {
    pub proved: usize,
    pub unproved: usize,
    /// Tag reads and conversions of a proved claim's erasure folded to the
    /// claimed type's own.
    pub folded: usize,
}

pub(super) fn block_id(at: usize) -> BlockId {
    BlockId(u32::try_from(at).expect("HIR block limit"))
}

/// How the operation `id` takes a value claimed to carry `tag`.
fn use_at(func: &Func, id: ValueId, tag: u32) -> Use {
    let numeric = tag == tags::NUMBER;
    match &func.value(id).kind {
        OpKind::StringFragment { .. } => Use::Text,
        OpKind::Call {
            callee: Callee::External(name),
            ..
        } if name == "nts_number_to_string" || name == "nts_bool_to_string" => Use::Text,
        OpKind::Binary {
            op: BinOp::Eq | BinOp::Ne,
            ..
        } if numeric => Use::Equal,
        OpKind::Binary {
            op: BinOp::Concat, ..
        } => Use::Other,
        OpKind::Binary { .. } if numeric => Use::Numeric,
        OpKind::Unary { op, .. } if numeric && *op != UnOp::Not => Use::Numeric,
        _ => Use::Other,
    }
}

/// Lowering tests for a pending raise immediately after a fallible conversion.
/// `ToPrimitive` of a primitive and the implicit formatter of a non-Symbol
/// primitive cannot raise there.
fn clear_conversion_poll(func: &mut Func, conversion: ValueId) {
    let flag = func
        .blocks
        .iter()
        .flat_map(|block| block.ops.windows(2))
        .find_map(|pair| {
            (pair[0] == conversion
                && matches!(&func.value(pair[1]).kind,
            OpKind::Call { callee: Callee::External(helper), args, .. }
                if helper == "nts_raising" && args.is_empty()))
            .then_some(pair[1])
        });
    if let Some(flag) = flag {
        func.values[flag.0 as usize].kind = OpKind::ConstInt(0);
    }
}

/// A claim the proof licensed reads at its view's type, and so does what
/// lowering converted as the erased value a claim is
/// (`lower::string_builtins`): its tag is the claimed one, and its text is
/// the narrow conversion lowering writes for a typed value, as a fragment
/// where a native `concat` already folded the conversion into one concatenation.
/// Answers how many operations folded; their decided branches are left to
/// the caller.
fn proved(func: &mut Func, claim: ValueId, native_fragments: bool) -> (usize, bool) {
    let ty = func.value(claim).ty.clone();
    let Some(tag) = claimed_tag(&ty) else {
        return (0, false);
    };
    let one_tag = accepted(tag).len() == 1;
    let readers = |func: &Func, value: ValueId| -> Vec<ValueId> {
        func.blocks
            .iter()
            .flat_map(|block| &block.ops)
            .copied()
            .filter(|&id| verify::reads(&func.value(id).kind).contains(value))
            .collect()
    };
    let erasures: Vec<ValueId> = readers(func, claim)
        .into_iter()
        .filter(|&id| {
            func.value(id).ty == HirType::Erased
                && matches!(func.value(id).kind, OpKind::Erase { value, .. } if value == claim)
        })
        .collect();
    let mut folded = 0;
    let mut conversion = false;
    for erased in erasures {
        if matches!(
            tag,
            tags::NUMBER | tags::BOOLEAN | tags::STRING | tags::BIGINT | tags::SYMBOL
        ) {
            for id in readers(func, erased) {
                if matches!(&func.value(id).kind, OpKind::Call {
                    callee: Callee::External(helper), args, ..
                } if helper == "nts_to_primitive" && args.first() == Some(&erased))
                {
                    func.values[id.0 as usize].kind = OpKind::Convert(erased);
                    clear_conversion_poll(func, id);
                    replace_uses(func, id, erased);
                    conversion = true;
                    folded += 1;
                }
            }
        }
        for id in readers(func, erased) {
            match &func.value(id).kind {
                OpKind::TagOf { value } if *value == erased && one_tag => {
                    func.values[id.0 as usize].kind = OpKind::ConstInt(i128::from(tag));
                    folded += 1;
                }
                OpKind::Call {
                    callee: Callee::External(helper),
                    args,
                    ..
                } if helper == "nts_value_to_number"
                    && tag == tags::NUMBER
                    && args.as_slice() == [erased]
                    && func.value(id).ty == ty =>
                {
                    replace_uses(func, id, claim);
                    folded += 1;
                }
                OpKind::Call {
                    callee: Callee::External(helper),
                    args,
                    ..
                } if helper == "nts_is_regexp"
                    && args.as_slice() == [erased]
                    && matches!(
                        tag,
                        tags::NUMBER | tags::BOOLEAN | tags::STRING | tags::SYMBOL | tags::BIGINT
                    ) =>
                {
                    func.values[id.0 as usize].kind = OpKind::ConstBool(false);
                    folded += 1;
                }
                OpKind::Call {
                    callee: Callee::External(helper),
                    args,
                    ..
                } if matches!(
                    helper.as_str(),
                    "nts_value_to_string" | "nts_value_to_implicit_string"
                ) && args.as_slice() == [erased] =>
                {
                    if helper == "nts_value_to_implicit_string" && one_tag && tag != tags::SYMBOL {
                        clear_conversion_poll(func, id);
                    }
                    let users = readers(func, id);
                    folded +=
                        usize::from(fold_format(func, id, claim, &ty, &users, native_fragments));
                }
                _ => {}
            }
        }
    }
    (folded, conversion)
}

fn fold_format(
    func: &mut Func,
    id: ValueId,
    claim: ValueId,
    ty: &HirType,
    readers: &[ValueId],
    native_fragments: bool,
) -> bool {
    let (format, narrow) = match ty {
        HirType::Float { bits: 64 } => (super::StringFormat::Number, "nts_number_to_string"),
        HirType::Bool => (super::StringFormat::Bool, "nts_bool_to_string"),
        HirType::Managed(ManagedType::String) => {
            replace_uses(func, id, claim);
            return true;
        }
        _ => return false,
    };
    // JVM fused concatenation consumes materialized strings.
    let into_one_concatenation = native_fragments
        && matches!(
            readers,
            [only] if matches!(&func.value(*only).kind,
                OpKind::ConcatParts(parts) if parts.iter().filter(|&&part| part == id).count() == 1)
        );
    let op = &mut func.values[id.0 as usize];
    if into_one_concatenation {
        op.kind = OpKind::StringFragment {
            input: claim,
            format,
        };
        op.ty = super::concat::FRAGMENT;
    } else {
        op.kind = OpKind::Call {
            callee: Callee::External(narrow.to_owned()),
            args: vec![claim],
            frame: None,
        };
    }
    true
}

/// A conversion proved unnecessary can leave entire dispatch arms dead.
/// Simplify their joins before specializing storage or counting references.
fn simplify_conversions(func: &mut Func) {
    loop {
        super::simplify::simplify(func);
        // Operand forwarding can expose an erasure to its tag read.
        super::simplify::simplify(func);
        let decided = super::fold::decide_primitive_dispatch(func);
        if decided != 0 {
            super::dce::prune_unreachable(func);
        }
        let params = func
            .blocks
            .iter()
            .flat_map(|block| block.params.iter().copied())
            .collect();
        if super::scalarize::drop_trivial(func, params) == 0 && decided == 0 {
            break;
        }
    }
}

/// An earlier fold can uncover a scalar producer under a result claim.
fn recovered_scalar(func: &Func, claim: ValueId) -> Option<ValueId> {
    let OpKind::Unerase { value: read, .. } = func.value(claim).kind else {
        return None;
    };
    let OpKind::Erase { value, .. } = func.value(read).kind else {
        return None;
    };
    let source = func.value(value);
    (source.ty == func.value(claim).ty
        && matches!(
            source.ty,
            HirType::Float { bits: 64 } | HirType::Bool | HirType::BigInt
        )
        && !is_claim(&source.kind))
    .then_some(value)
}

/// A claim no proof licensed: its uses take the read's own payload, and only
/// those that need the narrow representation test its tag, where they stand.
fn unproved(func: &mut Func, claim: ValueId) {
    let OpKind::Unerase {
        value: read,
        licence,
        ..
    } = func.value(claim).kind
    else {
        unreachable!("a claim is an unerase")
    };
    let ty = func.value(claim).ty.clone();
    let tag = claimed_tag(&ty).expect("lowering claims only a tagged representation");
    let absent = match licence {
        Licence::RepresentationClaim { absent } | Licence::StoredClaim { absent } => absent,
        Licence::Proved
        | Licence::Slots
        | Licence::FamilySlots
        | Licence::Fills
        | Licence::Copies
        | Licence::Class
        | Licence::NarrowedDictionary { .. } => unreachable!("a resolved claim"),
    };
    if matches!(licence, Licence::StoredClaim { .. }) {
        if let Some(at) = position_of(func, claim) {
            let (projected, _) = project(func, read, &ty, (tag, absent), Use::Other, at);
            replace_uses(func, claim, projected);
        }
        return;
    }
    // The uses that answer for any tag take the read itself.
    let users: Vec<ValueId> = func
        .blocks
        .iter()
        .flat_map(|block| &block.ops)
        .copied()
        .filter(|&id| verify::reads(&func.value(id).kind).contains(claim))
        .collect();
    for id in users {
        if matches!(func.value(id).kind, OpKind::Erase { value, .. } if value == claim)
            && func.value(id).ty == HirType::Erased
        {
            ask_keyed_calls(func, id);
            replace_uses(func, id, read);
        }
    }
    // The claim itself goes: each remaining use reads a projection whose tag
    // was tested just before it, so a value nothing narrow uses never stops.
    for block in &mut func.blocks {
        block.ops.retain(|&id| id != claim);
    }
    while let Some((block, position, use_)) = next_use(func, claim, tag) {
        if use_ == Use::Text {
            let rest = require_a_primitive(func, read, tag, (block, position));
            for id in func.blocks[rest.0 as usize].ops.clone() {
                if verify::reads(&func.value(id).kind).contains(claim)
                    && use_at(func, id, tag) == use_
                {
                    let op = &mut func.values[id.0 as usize];
                    op.kind = OpKind::Call {
                        callee: Callee::External("nts_value_to_string".to_owned()),
                        args: vec![read],
                        frame: None,
                    };
                    op.ty = HirType::Managed(ManagedType::String);
                }
            }
            continue;
        }
        let (projected, rest) = project(func, read, &ty, (tag, absent), use_, (block, position));
        let replace = |value| if value == claim { projected } else { value };
        // Every use of this kind left in the block takes the one projection.
        let ops = func.blocks[rest.0 as usize].ops.clone();
        for id in ops {
            if verify::reads(&func.value(id).kind).contains(claim) && use_at(func, id, tag) == use_
            {
                super::simplify::substitute(&mut func.values[id.0 as usize].kind, replace);
            }
        }
        if use_ == Use::Other {
            super::simplify::substitute_terminator(
                &mut func.blocks[rest.0 as usize].terminator,
                replace,
            );
        }
    }
}

/// Tell every keyed table call that takes the erasure `key` to ask the key what
/// it is (`tables::ERASED`). Lowering fixed the call's kind from its table's
/// key type, a promise about the key which an unproved claim cannot keep: the
/// string a wider alias put in a `Map<number, _>` would be hashed as a number.
fn ask_keyed_calls(func: &mut Func, key: ValueId) {
    for block in 0..func.blocks.len() {
        let mut position = 0;
        while position < func.blocks[block].ops.len() {
            let id = func.blocks[block].ops[position];
            position += 1;
            let kind_at = match &func.value(id).kind {
                OpKind::Call {
                    callee: Callee::External(helper),
                    args,
                    ..
                } if args.contains(&key) => super::tables::kind_at(helper),
                _ => None,
            };
            let Some(kind_at) = kind_at else { continue };
            // A constant of its own: the promised kind's may have other uses.
            let origin = func.value(id).origin.clone();
            let asked = ValueId(u32::try_from(func.values.len()).expect("HIR value limit"));
            func.values.push(Op {
                kind: OpKind::ConstInt(i128::from(super::tables::ERASED)),
                ty: super::tables::KIND_TYPE,
                origin,
            });
            func.blocks[block].ops.insert(position - 1, asked);
            position += 1;
            if let OpKind::Call { args, .. } = &mut func.values[id.0 as usize].kind {
                args[kind_at] = asked;
            }
        }
    }
}

/// The block that holds the operation `id`, and its position there.
fn position_of(func: &Func, id: ValueId) -> Option<(BlockId, usize)> {
    func.blocks.iter().enumerate().find_map(|(at, block)| {
        let position = block.ops.iter().position(|&op| op == id)?;
        Some((block_id(at), position))
    })
}

/// The first remaining use of `claim`: its block, its position there (the
/// terminator's is past the last operation) and how it takes the value.
fn next_use(func: &Func, claim: ValueId, tag: u32) -> Option<(BlockId, usize, Use)> {
    func.blocks.iter().enumerate().find_map(|(at, block)| {
        block
            .ops
            .iter()
            .position(|&id| verify::reads(&func.value(id).kind).contains(claim))
            .map(|position| {
                (
                    block_id(at),
                    position,
                    use_at(func, block.ops[position], tag),
                )
            })
            .or_else(|| {
                verify::terminator_operands(&block.terminator)
                    .contains(&claim)
                    .then(|| (block_id(at), block.ops.len(), Use::Other))
            })
    })
}

fn replace_uses(func: &mut Func, old: ValueId, new: ValueId) {
    let replace = |value| if value == old { new } else { value };
    for block in &mut func.blocks {
        for &id in &block.ops {
            super::simplify::substitute(&mut func.values[id.0 as usize].kind, replace);
        }
        super::simplify::substitute_terminator(&mut block.terminator, replace);
    }
    for block in &mut func.blocks {
        block.ops.retain(|&id| id != old);
    }
}

/// Stop by name before the operation at `at` unless `read` is a primitive with
/// a text of its own. Answers the block that now holds the operation.
fn require_a_primitive(
    func: &mut Func,
    read: ValueId,
    tag: u32,
    (block, position): (BlockId, usize),
) -> BlockId {
    let origin = func.value(read).origin.clone();
    let mut build = Build { func, origin };
    let rest = build.block();
    let stop = build.block();
    build.split(block, position, rest);
    let held = build.push(block, OpKind::TagOf { value: read }, TAG);
    // `undefined`, a boolean, a number and a string are the tags below a
    // function's.
    let bound = build.push(block, OpKind::ConstInt(i128::from(tags::FUNCTION)), TAG);
    let mut primitive = build.push(
        block,
        OpKind::Binary {
            op: BinOp::Lt,
            lhs: held,
            rhs: bound,
        },
        HirType::Bool,
    );
    for accepts in [tags::NULL, tags::BIGINT] {
        let rhs = build.compare(block, held, accepts);
        primitive = build.push(
            block,
            OpKind::Binary {
                op: BinOp::BitOr,
                lhs: primitive,
                rhs,
            },
            HirType::Bool,
        );
    }
    build.end(block, branch(primitive, rest, stop));
    build.stop(stop, declined(tag));
    rest
}

/// `read`'s payload as `use_` takes it, tested at `at` (a block and the
/// position of the use there): the payload where the tag is `tag` or the
/// pointer's declared absence, the absences `use_` gives a number, and a
/// stop by name for anything else.
/// Splits the block there; answers the projection and the block that now
/// holds the use and everything after it.
///
/// Where the payload is the only way to the use, the use reads the payload
/// itself, in the block that unerased it. A parameter there would have one
/// source and hide the unerase from what follows a value to its reads: a
/// field read through it loses its proof that every stored layout keeps the
/// field in that place (`interface_access::read_contracts`).
fn project(
    func: &mut Func,
    read: ValueId,
    ty: &HirType,
    (tag, absent): (u32, Absent),
    use_: Use,
    (block, position): (BlockId, usize),
) -> (ValueId, BlockId) {
    let origin = func.value(read).origin.clone();
    let mut build = Build { func, origin };
    let present = build.block();
    let stop = build.block();
    // Without an absence the use can take, any other tag stops at once.
    let null_reads_as = use_.null_reads_as(tag);
    let other = if null_reads_as.is_some() {
        build.block()
    } else {
        stop
    };

    // Keep the use after the checked payload, or after the absence join.
    let rest = if null_reads_as.is_some() {
        build.block()
    } else {
        present
    };
    let payload = build.push(
        present,
        OpKind::Unerase {
            value: read,
            failure: None,
            licence: Licence::Proved,
            slots: super::Absent::Impossible,
        },
        ty.clone(),
    );
    build.split(block, position, rest);
    let held = build.push(block, OpKind::TagOf { value: read }, TAG);
    let carries = build.accepts(block, held, tag, absent);
    build.end(block, branch(carries, present, other));

    build.stop(stop, declined(tag));

    let Some(null_is) = null_reads_as else {
        return (payload, present);
    };

    let projected = build.value(OpKind::BlockParam(0), ty.clone());
    build.func.blocks[rest.0 as usize].params.push(projected);
    build.end(
        present,
        Terminator::Jump {
            target: rest,
            args: vec![payload],
        },
    );
    let undefined = build.compare(other, held, tags::UNDEFINED);
    let null = build.compare(other, held, tags::NULL);
    let absent = build.push(
        other,
        OpKind::Binary {
            op: BinOp::BitOr,
            lhs: undefined,
            rhs: null,
        },
        HirType::Bool,
    );
    let absences = build.block();
    build.end(other, branch(absent, absences, stop));
    // Each absence reaches the merge on an edge of its own: a block
    // passing two values to one successor is not a phi LLVM can spell.
    let when_null = build.block();
    let when_undefined = build.block();
    build.end(absences, branch(null, when_null, when_undefined));
    for (at, number) in [(when_null, null_is), (when_undefined, f64::NAN)] {
        let constant = build.push(at, OpKind::ConstFloat(number), ty.clone());
        build.end(
            at,
            Terminator::Jump {
                target: rest,
                args: vec![constant],
            },
        );
    }
    (projected, rest)
}

pub(super) const TAG: HirType = HirType::Int {
    bits: 32,
    signed: false,
};

pub(super) fn branch(cond: ValueId, then_target: BlockId, else_target: BlockId) -> Terminator {
    Terminator::Branch {
        cond,
        then_target,
        then_args: Vec::new(),
        else_target,
        else_args: Vec::new(),
    }
}

/// Appends a projection's operations, each with the read's origin.
pub(super) struct Build<'f> {
    pub(super) func: &'f mut Func,
    pub(super) origin: super::Origin,
}

impl Build<'_> {
    pub(super) fn block(&mut self) -> BlockId {
        self.func.blocks.push(Block {
            params: Vec::new(),
            ops: Vec::new(),
            terminator: Terminator::Unreachable,
        });
        block_id(self.func.blocks.len() - 1)
    }

    fn value(&mut self, kind: OpKind, ty: HirType) -> ValueId {
        let id = ValueId(u32::try_from(self.func.values.len()).expect("HIR value limit"));
        self.func.values.push(Op {
            kind,
            ty,
            origin: self.origin.clone(),
        });
        id
    }

    pub(super) fn push(&mut self, block: BlockId, kind: OpKind, ty: HirType) -> ValueId {
        let id = self.value(kind, ty);
        self.func.blocks[block.0 as usize].ops.push(id);
        id
    }

    /// Move what `block` holds from `position` on, with its terminator, into
    /// the block `rest`, after any operations already there.
    pub(super) fn split(&mut self, block: BlockId, position: usize, rest: BlockId) {
        let from = &mut self.func.blocks[block.0 as usize];
        let ops = from.ops.split_off(position);
        let terminator = std::mem::replace(&mut from.terminator, Terminator::Unreachable);
        let rest = &mut self.func.blocks[rest.0 as usize];
        rest.ops.extend(ops);
        rest.terminator = terminator;
    }

    /// Fill `block` with a stop that says `why`: a native stop is not a
    /// JavaScript completion, as in `claimed_reads`.
    pub(super) fn stop(&mut self, block: BlockId, why: &str) {
        let reason = self.push(
            block,
            OpKind::ConstString(why.to_owned().into()),
            HirType::Managed(ManagedType::String),
        );
        self.push(
            block,
            OpKind::Call {
                callee: Callee::External("nts_assertion_failed".to_owned()),
                args: vec![reason],
                frame: None,
            },
            HirType::Void,
        );
        self.end(block, Terminator::Unreachable);
    }

    pub(super) fn compare(&mut self, block: BlockId, held: ValueId, tag: u32) -> ValueId {
        let expected = self.push(block, OpKind::ConstInt(i128::from(tag)), TAG);
        self.push(
            block,
            OpKind::Binary {
                op: BinOp::Eq,
                lhs: held,
                rhs: expected,
            },
            HirType::Bool,
        )
    }

    fn accepts(&mut self, block: BlockId, held: ValueId, tag: u32, absent: Absent) -> ValueId {
        let absence = match absent {
            Absent::Impossible => None,
            Absent::Null => Some(tags::NULL),
            Absent::Undefined => Some(tags::UNDEFINED),
        };
        let mut allowed = accepted(tag).iter().copied().chain(absence);
        let first = allowed.next().expect("a claimed tag accepts itself");
        let first = self.compare(block, held, first);
        allowed.fold(first, |either, tag| {
            let this = self.compare(block, held, tag);
            self.push(
                block,
                OpKind::Binary {
                    op: BinOp::BitOr,
                    lhs: either,
                    rhs: this,
                },
                HirType::Bool,
            )
        })
    }

    pub(super) fn end(&mut self, block: BlockId, terminator: Terminator) {
        self.func.blocks[block.0 as usize].terminator = terminator;
    }
}

/// A prepared program's claims: every one should have been resolved.
#[must_use]
pub fn unresolved(program: &Program) -> Vec<verify::Invalid> {
    program
        .funcs
        .iter()
        .flat_map(|func| {
            func.blocks
                .iter()
                .flat_map(|block| &block.ops)
                .filter(|&&id| is_claim(&func.value(id).kind))
                .map(|&value| verify::Invalid::UnresolvedClaim {
                    func: func.name.clone(),
                    value,
                })
        })
        .collect()
}
