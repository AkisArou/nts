//! Materialize a tree of string concatenations once, at its last link.
//!
//! The input HIR already evaluates and converts each operand at its source
//! position. Only concatenations and the temporary strings of pure primitive
//! formatters disappear. Calls, raises and all other operands keep their
//! positions, and keeping a string as an operand of the final copy makes
//! ownership hold it (and its slice owner) through that copy.

use super::{
    BinOp, BlockId, Callee, Func, HirType, ManagedType, Op, OpKind, StringFormat, Terminator,
    ValueId, native, operands_of, operands_of_terminator, own::ReferenceConsumption,
};
use rustc_hash::{FxHashMap, FxHashSet};

mod cells;

const STRING: HirType = HirType::Managed(ManagedType::String);
pub(super) const FRAGMENT: HirType = HirType::NativePointer(native::Pointee::Void);

#[derive(Clone, Copy)]
enum Read {
    None,
    Once(ValueId),
    Observed,
}

impl Read {
    fn record(&mut self, user: Option<ValueId>) {
        *self = match (*self, user) {
            (Self::None, Some(user)) => Self::Once(user),
            _ => Self::Observed,
        };
    }

    fn only(self, user: ValueId) -> bool {
        matches!(self, Self::Once(at) if at == user)
    }
}

fn concat(op: &Op) -> Option<(ValueId, ValueId)> {
    match op.kind {
        OpKind::Binary {
            op: BinOp::Concat,
            lhs,
            rhs,
        } if op.ty == STRING => Some((lhs, rhs)),
        _ => None,
    }
}

/// Whether `func` holds a string concatenation. Planning has nothing to fold
/// without one, so this is the one test of whether there is a plan to make, for
/// [`plan`] and for the program-wide facts only a plan reads.
pub(super) fn has_concatenation(func: &Func) -> bool {
    func.values.iter().any(|op| concat(op).is_some())
}

fn conversion(op: &Op) -> Option<(ValueId, StringFormat)> {
    let OpKind::Call {
        callee: Callee::External(name),
        args,
        frame: None,
    } = &op.kind
    else {
        return None;
    };
    let [value] = args.as_slice() else {
        return None;
    };
    let format = match name.as_str() {
        "nts_number_to_string" => StringFormat::Number,
        "nts_bool_to_string" => StringFormat::Bool,
        "nts_bigint_to_string" => StringFormat::BigInt,
        _ => return None,
    };
    Some((*value, format))
}

#[derive(Default)]
pub(super) struct Fold {
    copies: Vec<(ValueId, Vec<ValueId>)>,
    formats: Vec<(ValueId, ValueId, StringFormat)>,
    removed: FxHashSet<ValueId>,
    /// Tests of a folded link's refusal past the string limit that a later
    /// link's test covers: nothing observable comes between them.
    covered: Vec<ValueId>,
    /// Tests of a folded link's refusal that stay where they are, because
    /// something observable follows them, measured from the parts that link
    /// would have copied.
    measured: Vec<(ValueId, Vec<ValueId>)>,
}

impl Fold {
    /// Apply to a fresh copy of the original, after destination variants have
    /// taken what they need from the unchanged body.
    pub(super) fn apply(&self, func: &mut Func, limit: super::string_limit::StringLimit) {
        if self.copies.is_empty() {
            return;
        }
        for &(value, input, format) in &self.formats {
            let op = &mut func.values[value.0 as usize];
            op.kind = OpKind::StringFragment { input, format };
            op.ty = FRAGMENT;
        }
        for (root, parts) in &self.copies {
            func.values[root.0 as usize].kind = OpKind::ConcatParts(parts.clone());
        }
        for &test in &self.covered {
            func.values[test.0 as usize].kind = OpKind::ConstBool(false);
        }
        for (test, parts) in &self.measured {
            measure_refusal(func, *test, parts, limit);
        }
        for block in &mut func.blocks {
            block.ops.retain(|id| !self.removed.contains(id));
        }
    }
}

/// The test `test` of a folded link's refusal, as the sum of the lengths of
/// `parts`, the link's parts, past the limit: the copy it stood for is gone,
/// and the test stays before what follows it.
fn measure_refusal(
    func: &mut Func,
    test: ValueId,
    parts: &[ValueId],
    limit: super::string_limit::StringLimit,
) {
    const LENGTH: HirType = HirType::Int {
        bits: 64,
        signed: true,
    };
    let origin = func.value(test).origin.clone();
    let mut added = Vec::new();
    let mut push = |func: &mut Func, kind: OpKind, ty: HirType| {
        let id = ValueId(u32::try_from(func.values.len()).unwrap_or(u32::MAX));
        func.values.push(Op {
            kind,
            ty,
            origin: origin.clone(),
        });
        added.push(id);
        id
    };
    let mut total = None;
    for &part in parts {
        let units = push(func, OpKind::Length(part), LENGTH);
        total = Some(match total {
            None => units,
            Some(sum) => push(
                func,
                OpKind::Binary {
                    op: BinOp::Add,
                    lhs: sum,
                    rhs: units,
                },
                LENGTH,
            ),
        });
    }
    let Some(total) = total else {
        func.values[test.0 as usize].kind = OpKind::ConstBool(false);
        return;
    };
    let limit = push(func, OpKind::ConstInt(i128::from(limit.units())), LENGTH);
    func.values[test.0 as usize].kind = OpKind::Binary {
        op: BinOp::Gt,
        lhs: total,
        rhs: limit,
    };
    for block in &mut func.blocks {
        if let Some(at) = block.ops.iter().position(|op| *op == test) {
            block.ops.splice(at..at, added);
            break;
        }
    }
}

/// Whether a folded link's refusal test `test` is covered by the next link
/// `parent`'s, tested by `parent_tests`: the test's branch goes on to the
/// block that holds `parent`, nothing observable comes between them, and a
/// test of `parent` throws where this one would, with the same state
/// ([`super::string_limit::same_throw`]). That link is at least as long, so
/// it refuses wherever this one would, and nobody can tell the throw moved.
fn covered(
    func: &Func,
    test: ValueId,
    (parent, parent_tests): (ValueId, &[ValueId]),
    locations: &[(BlockId, usize)],
) -> bool {
    let throws_alike = super::string_limit::throw_of(func, test).is_some_and(|throws| {
        parent_tests.iter().any(|&later| {
            super::string_limit::throw_of(func, later)
                .is_some_and(|later| super::string_limit::same_throw(func, throws, later))
        })
    });
    if !throws_alike {
        return false;
    }
    let (block, position) = locations[test.0 as usize];
    let (parent_block, parent_position) = locations[parent.0 as usize];
    let ops = &func.blocks[block.0 as usize].ops;
    let quiet = |ops: &[ValueId]| {
        ops.iter()
            .all(|&op| super::string_limit::unobservable(func.value(op)))
    };
    if block == parent_block {
        return position < parent_position && quiet(&ops[position + 1..parent_position]);
    }
    let Terminator::Branch {
        cond, else_target, ..
    } = &func.blocks[block.0 as usize].terminator
    else {
        return false;
    };
    *cond == test
        && *else_target == parent_block
        && quiet(&ops[position + 1..])
        && quiet(&func.blocks[parent_block.0 as usize].ops[..parent_position])
}

/// The parts a folded link `value` would have copied, in order: the leaves of
/// its tree below the links folded with it.
fn link_parts(func: &Func, value: ValueId, inner: &FxHashSet<ValueId>, parts: &mut Vec<ValueId>) {
    match concat(func.value(value)) {
        Some((lhs, rhs)) if inner.contains(&value) => {
            link_parts(func, lhs, inner, parts);
            link_parts(func, rhs, inner, parts);
        }
        _ => parts.push(value),
    }
}

/// What planning a function's folds reads of it: each value's readers, each
/// concatenation's refusal tests, each refusal null's test counts, where each
/// value is, and the concatenations in reverse postorder.
struct Scan {
    reads: Vec<Read>,
    tests: FxHashMap<ValueId, Vec<ValueId>>,
    /// Each refusal test's null, and how many tests compare with it, then how
    /// many of them a fold rewrites: a null only rewritten tests read goes
    /// with them.
    nulls: FxHashMap<ValueId, (usize, usize)>,
    locations: Vec<(BlockId, usize)>,
    operations: Vec<ValueId>,
}

fn scan(func: &Func, fragments: bool) -> Scan {
    let order = super::flow::reverse_postorder(func);
    let mut reads = vec![Read::None; func.values.len()];
    let mut tests: FxHashMap<ValueId, Vec<ValueId>> = FxHashMap::default();
    let mut nulls: FxHashMap<ValueId, (usize, usize)> = FxHashMap::default();
    let mut locations = vec![(BlockId(0), 0); func.values.len()];
    let mut operations = Vec::new();
    for at in order {
        let block = &func.blocks[at.0 as usize];
        for &id in &block.params {
            locations[id.0 as usize] = (at, 0);
        }
        for (position, &id) in block.ops.iter().enumerate() {
            locations[id.0 as usize] = (at, position);
            // A refusal test reads no unit of the string; a folded link's
            // is kept or covered below.
            if let Some(tested) = super::string_limit::refused(func, func.value(id))
                && concat(func.value(tested)).is_some()
            {
                tests.entry(tested).or_default().push(id);
                nulls.entry(null_of(func, id)).or_default().0 += 1;
                continue;
            }
            for operand in operands_of(&func.value(id).kind) {
                // A primitive format's frame descriptor supplies the same length
                // as the string it replaces. This read need not force a copy.
                if fragments
                    && matches!(func.value(id).kind, OpKind::Length(_))
                    && conversion(func.value(operand)).is_some()
                {
                    continue;
                }
                reads[operand.0 as usize].record(Some(id));
            }
            if concat(func.value(id)).is_some() {
                operations.push(id);
            }
        }
        for operand in operands_of_terminator(&block.terminator) {
            reads[operand.0 as usize].record(None);
        }
    }
    Scan {
        reads,
        tests,
        nulls,
        locations,
        operations,
    }
}

/// The links one copy folds, with what deciding their refusal tests reads.
struct Links<'a> {
    inner: &'a [ValueId],
    parents: &'a FxHashMap<ValueId, ValueId>,
    tests: &'a FxHashMap<ValueId, Vec<ValueId>>,
    locations: &'a [(BlockId, usize)],
}

impl Links<'_> {
    /// Each folded link's refusal test is covered by the copy's own, or
    /// measures the link's parts where it stands; `nulls` counts the tests of
    /// each null this rewrites.
    fn settle_tests(
        &self,
        func: &Func,
        nulls: &mut FxHashMap<ValueId, (usize, usize)>,
        plan: &mut Fold,
    ) {
        let folded: FxHashSet<ValueId> = self.inner.iter().copied().collect();
        for &link in self.inner {
            let Some(link_tests) = self.tests.get(&link) else {
                continue;
            };
            let parent = self.parents[&link];
            let parent_tests = self.tests.get(&parent).map_or(&[][..], Vec::as_slice);
            for &test in link_tests {
                nulls.entry(null_of(func, test)).or_default().1 += 1;
                if covered(func, test, (parent, parent_tests), self.locations) {
                    plan.covered.push(test);
                } else {
                    let mut parts = Vec::new();
                    link_parts(func, link, &folded, &mut parts);
                    plan.measured.push((test, parts));
                }
            }
        }
    }
}

pub(super) enum Storage<'a> {
    Native(Option<Reuse<'a>>),
    Jvm(FxHashSet<ValueId>),
}

pub(super) fn plan(func: &Func, storage: Storage<'_>) -> Fold {
    if !has_concatenation(func) {
        return Fold::default();
    }
    let fragments = matches!(storage, Storage::Native(_));
    let Scan {
        reads,
        tests,
        mut nulls,
        locations,
        operations,
    } = scan(func, fragments);
    let mut revisits = FxHashMap::default();
    let mut same_execution = |producer: ValueId, copy: ValueId| {
        let producer = locations[producer.0 as usize].0;
        let copy = locations[copy.0 as usize].0;
        // A copy block that can run again before its producer would copy the
        // same prefix repeatedly. Keep that prefix at its original frequency.
        producer == copy
            || !*revisits
                .entry((producer, copy))
                .or_insert_with(|| super::loops::revisits_without(func, copy, Some(producer)))
    };
    let destinations = match storage {
        Storage::Native(None) => FxHashSet::default(),
        Storage::Jvm(held) => held,
        Storage::Native(Some(reuse)) => destinations(
            func,
            &operations,
            &locations,
            &reads,
            reuse,
            &mut same_execution,
        ),
    };

    let mut plan = Fold::default();
    for id in operations.into_iter().rev() {
        if plan.removed.contains(&id) || destinations.contains(&id) {
            continue;
        }
        let (lhs, rhs) = concat(func.value(id)).expect("collected concatenation");
        let mut pending = vec![(id, rhs), (id, lhs)];
        let mut inner = Vec::new();
        let mut parents = FxHashMap::default();
        let mut parts = Vec::new();
        while let Some((parent, value)) = pending.pop() {
            if reads[value.0 as usize].only(parent)
                && !destinations.contains(&value)
                && let Some((lhs, rhs)) = concat(func.value(value))
                && same_execution(value, id)
            {
                inner.push(value);
                parents.insert(value, parent);
                pending.push((value, rhs));
                pending.push((value, lhs));
            } else {
                parts.push((parent, value));
            }
        }
        let format = |parent, value: ValueId| {
            (fragments && reads[value.0 as usize].only(parent))
                .then(|| conversion(func.value(value)))
                .flatten()
        };
        if inner.is_empty()
            && !parts
                .iter()
                .any(|&(parent, value)| format(parent, value).is_some())
        {
            continue;
        }
        let mut borrowed = Vec::with_capacity(parts.len());
        for (parent, value) in parts {
            if let Some((input, format)) = format(parent, value) {
                plan.formats.push((value, input, format));
            }
            borrowed.push(value);
        }
        plan.copies.push((id, borrowed));
        let links = Links {
            inner: &inner,
            parents: &parents,
            tests: &tests,
            locations: &locations,
        };
        links.settle_tests(func, &mut nulls, &mut plan);
        plan.removed.extend(inner);
    }
    plan.removed
        .extend(nulls.into_iter().filter_map(|(null, (tests, rewritten))| {
            (tests == rewritten && matches!(reads[null.0 as usize], Read::None)).then_some(null)
        }));
    plan
}

/// The null a refusal test `test` compares its string with.
fn null_of(func: &Func, test: ValueId) -> ValueId {
    match func.value(test).kind {
        OpKind::Binary { rhs, .. } => rhs,
        _ => unreachable!("a refusal test is a comparison with null"),
    }
}

pub(super) struct Reuse<'a> {
    pub(super) consumes: &'a ReferenceConsumption,
    pub(super) accumulation: &'a Accumulation,
    pub(super) builders: FxHashSet<ValueId>,
}

fn destinations(
    func: &Func,
    concats: &[ValueId],
    locations: &[(BlockId, usize)],
    reads: &[Read],
    reuse: Reuse<'_>,
    same_execution: &mut impl FnMut(ValueId, ValueId) -> bool,
) -> FxHashSet<ValueId> {
    let mut destinations = reuse.builders;
    destinations.extend(reuse.accumulation.appends.iter().copied());
    let live = std::cell::OnceCell::new();
    let incoming = std::cell::OnceCell::new();
    let made_with_room = super::appended_results::consumed_left_sides(func);
    let mut grown = destinations.clone();
    for &id in concats {
        let (lhs, _) = concat(func.value(id)).expect("collected concatenation");
        let (block, position) = locations[id.0 as usize];
        let consumes_left = !matches!(func.value(lhs).kind, OpKind::ConstString(_))
            && super::own::fresh(func, lhs, reuse.consumes, &mut FxHashSet::default())
            && live
                .get_or_init(|| {
                    super::liveness::analyze(func).map_err(super::liveness::Failure::for_optional)
                })
                .as_ref()
                .is_ok_and(|live| super::own::dies_at(func, live, block.0 as usize, position, lhs));
        if consumes_left || made_with_room.contains(&id) {
            grown.insert(id);
        }
        let can_fold = concat(func.value(lhs)).is_some()
            && !destinations.contains(&lhs)
            && reads[lhs.0 as usize].only(id);
        // A materialized buffer grown by appends can have spare capacity.
        // Keep it as a destination when it dies here, so appending the suffix
        // can reuse its storage. A finite chain's own prefix still folds.
        if !consumes_left || destinations.contains(&id) || can_fold || !same_execution(lhs, id) {
            continue;
        }
        if has_append_storage(
            func,
            lhs,
            locations,
            &incoming,
            &grown,
            &mut FxHashSet::default(),
        ) {
            destinations.insert(id);
        }
    }
    destinations
}

type Predecessors = Vec<Vec<(BlockId, Vec<ValueId>)>>;

/// A concatenation or an explicit consuming helper can leave a grown buffer.
/// A parameter the function takes over may be its caller's accumulator.
/// Plain strings, including constants, give no such evidence.
fn has_append_storage(
    func: &Func,
    id: ValueId,
    locations: &[(BlockId, usize)],
    incoming: &std::cell::OnceCell<Predecessors>,
    grown: &FxHashSet<ValueId>,
    seen: &mut FxHashSet<ValueId>,
) -> bool {
    match &func.value(id).kind {
        OpKind::Binary {
            op: BinOp::Concat, ..
        } => grown.contains(&id),
        OpKind::Param(_) => true,
        OpKind::Call {
            callee: Callee::External(name),
            ..
        } => {
            name == "nts_str_concat_grown"
                || super::runtime::CONSUMES_STRING.contains(&name.as_str())
        }
        OpKind::BlockParam(slot) if seen.insert(id) => {
            let block = locations[id.0 as usize].0;
            incoming.get_or_init(|| super::loops::predecessors(func))[block.0 as usize]
                .iter()
                .filter_map(|(_, args)| args.get(*slot as usize))
                .any(|&arg| has_append_storage(func, arg, locations, incoming, grown, seen))
        }
        _ => false,
    }
}

#[derive(Default)]
pub(super) struct Accumulation {
    appends: FxHashSet<ValueId>,
    pub(super) returned: bool,
}

/// A chain that flows into a loop accumulator's seed keeps its destination.
/// A chain used as an append's right-hand side is a fresh exact copy. Only a
/// left operand or an identity carries the accumulation into the next link.
pub(super) fn accumulations(program: &super::Program) -> Vec<Accumulation> {
    let captures = cells::Facts::new(program);
    program
        .funcs
        .iter()
        .enumerate()
        .map(|(index, func)| accumulation(func, index, &captures))
        .collect()
}

fn accumulation(func: &Func, index: usize, captures: &cells::Facts<'_>) -> Accumulation {
    let string_phi = func.blocks.iter().any(|block| {
        block
            .params
            .iter()
            .any(|&value| func.value(value).ty == STRING)
    });
    let stores: Vec<_> = cells::stores(func).collect();
    if !string_phi && stores.is_empty() {
        return Accumulation::default();
    }
    let mut edges = vec![Vec::new(); func.values.len()];
    let mut concats = Vec::new();
    for &id in func.blocks.iter().flat_map(|block| &block.ops) {
        let kind = &func.value(id).kind;
        let prefix = if let Some((lhs, _)) = concat(func.value(id)) {
            concats.push((id, lhs));
            Some(lhs)
        } else {
            super::carried_source(kind)
        };
        if let Some(prefix) = prefix {
            edges[prefix.0 as usize].push(id.0 as usize);
        }
    }
    for (block, incoming) in func.blocks.iter().zip(super::loops::predecessors(func)) {
        for (_, args) in incoming {
            for (&arg, &param) in args.iter().zip(&block.params) {
                edges[arg.0 as usize].push(param.0 as usize);
            }
        }
    }
    if concats.is_empty() {
        return Accumulation::default();
    }
    let mut result = if string_phi {
        classify_accumulation(func, &edges, &concats)
    } else {
        Accumulation::default()
    };
    if captures.add_edges(func, index, &stores, &mut edges) {
        // A cell recurrence prevents copying the accumulator. Its access
        // rules do not certify a destination that a caller can take over.
        result.appends = classify_accumulation(func, &edges, &concats).appends;
    }
    result
}

fn classify_accumulation(
    func: &Func,
    edges: &[Vec<usize>],
    concats: &[(ValueId, ValueId)],
) -> Accumulation {
    let components = super::strongly_connected(edges);
    let cyclic: Vec<_> = concats
        .iter()
        .filter(|&&(id, lhs)| components[id.0 as usize] == components[lhs.0 as usize])
        .map(|&(id, _)| id.0 as usize)
        .collect();
    if cyclic.is_empty() {
        return Accumulation::default();
    }
    let mut incoming = vec![Vec::new(); edges.len()];
    for (from, targets) in edges.iter().enumerate() {
        for &to in targets {
            incoming[to].push(from);
        }
    }
    let upstream = walk(&incoming, &cyclic);
    let downstream = walk(edges, &cyclic);
    Accumulation {
        appends: concats
            .iter()
            .filter_map(|&(id, _)| upstream.contains(&(id.0 as usize)).then_some(id))
            .collect(),
        returned: func.blocks.iter().any(|block| {
            matches!(block.terminator, Terminator::Return(Some(result)) if downstream.contains(&(result.0 as usize)))
        }),
    }
}

fn walk(edges: &[Vec<usize>], roots: &[usize]) -> FxHashSet<usize> {
    let mut reached = FxHashSet::default();
    let mut pending = roots.to_vec();
    while let Some(at) = pending.pop() {
        if reached.insert(at) {
            pending.extend(&edges[at]);
        }
    }
    reached
}

/// Format each number fragment whose input is a signed int32 as one
/// ([`StringFormat::Int32`]), with the digits its input's facts prove at the
/// fragment's own block. An int32 widened to the formatter's double keeps its
/// digits, so the widening is looked through.
///
/// The bound is a claim about the input's value wherever the fragment runs.
/// It is taken last, from the final facts (beside `bounds::eliminate_checks`):
/// the passes after it move a fragment only with the copy that reads it and
/// under the same conditions (an outlined cold region), and none merges two
/// fragments whose formats differ. Returns how many fragments changed.
pub(super) fn format_int32_fragments(func: &mut Func, analysis: &super::flow::Analysis) -> usize {
    const INT32: HirType = HirType::Int {
        bits: 32,
        signed: true,
    };
    let mut changed = Vec::new();
    for (index, block) in func.blocks.iter().enumerate() {
        let at = BlockId(u32::try_from(index).unwrap_or(u32::MAX));
        for &value in &block.ops {
            let OpKind::StringFragment {
                input,
                format: StringFormat::Number,
            } = func.value(value).kind
            else {
                continue;
            };
            let source = match func.value(input).kind {
                OpKind::Convert(source) if func.value(input).ty == HirType::NUMBER => source,
                _ => input,
            };
            if func.value(source).ty != INT32 {
                continue;
            }
            let digits = super::Digits::of(analysis.get_at(at, source));
            changed.push((value, source, digits));
        }
    }
    for &(value, source, digits) in &changed {
        func.values[value.0 as usize].kind = OpKind::StringFragment {
            input: source,
            format: StringFormat::Int32(digits),
        };
    }
    changed.len()
}
