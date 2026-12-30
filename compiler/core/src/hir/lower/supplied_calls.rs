//! Select the lossless uniform ABI for callables that observe which arguments were supplied.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use rustc_hash::FxHashMap;

use super::uniform_inputs::{PositionalCall, SpreadAbsence, SuppliedShape, packed_arguments_type};
use super::{
    Absent, Arrivals, ClassTest, Func, FuncBuilder, HirType, LoweringSnapshot, ManagedType, Op,
    OpKind, ParamShape, Program, Terminator, TypeId, UniformSite, ValueId,
};
use crate::hir::{
    Block, BlockId, Callee, SuppliedCall, UNIFORM_ARGUMENTS, typed_signatures::SignatureEntry,
};

// Each physical argument is a one-slot JVM reference, including the receiver
// and the call's JavaScript this value. Both forms of the entry must fit.
const MAX_INLINE_ARGUMENTS: usize = 255 - UNIFORM_ARGUMENTS;

fn shape_at(site: &UniformSite, caller: &Func) -> SuppliedShape {
    let tail = &site.supplied_args()[UNIFORM_ARGUMENTS..];
    let positions = tail.len() - usize::from(site.spread.is_some());
    SuppliedShape {
        positions,
        packed: tail.len() > MAX_INLINE_ARGUMENTS,
        spread: site.spread.map(|absence| {
            let id = tail[positions];
            (caller.values[id.0 as usize].ty.clone(), absence)
        }),
        tuple_absences: site.tuple_absences.clone(),
    }
}

fn positional_slot(program: &Program, caller: &Func, call: ValueId) -> Option<u32> {
    let OpKind::Call {
        callee: Callee::Closure { slot },
        ..
    } = &caller.values[call.0 as usize].kind
    else {
        return None;
    };
    (Some(*slot) == program.erased_call_slot || Some(*slot) == program.raising_call_slot)
        .then_some(*slot)
}

#[derive(Clone, Default)]
struct Targets {
    known: BTreeSet<usize>,
    open: bool,
}

impl Targets {
    fn argument_count(&self, bodies: &[ArgumentCount], opaque: ArgumentCount) -> ArgumentCount {
        self.known
            .iter()
            .map(|&at| bodies[at])
            .chain(self.open.then_some(opaque))
            .max()
            .unwrap_or_default()
    }

    fn needs_supplied_entry(
        &self,
        needs_supplied: impl Fn(&usize) -> bool,
        opaque_needs_supplied_entry: bool,
    ) -> bool {
        self.known.iter().any(needs_supplied) || (self.open && opaque_needs_supplied_entry)
    }

    fn positional_call(
        &self,
        program: &Program,
        bodies: &[Option<BodyShape>],
        callable: &BTreeSet<usize>,
        signature: usize,
        slot: u32,
    ) -> PositionalCall {
        let written_arity = program.layouts[signature]
            .types
            .iter()
            .find_map(|ty| program.signature_faces.get(ty))
            .map_or(0, |face| {
                face.params.iter().take_while(|part| !part.rest).count()
            });
        let candidates: BTreeSet<_> = self
            .known
            .iter()
            .chain(callable.iter().filter(|_| self.open))
            .copied()
            .collect();
        let mut by_arity = BTreeMap::<usize, Vec<TypeId>>::new();
        for at in candidates {
            if let Some(body) = &bodies[at]
                && let Some(class) = closure_class(program, at)
            {
                by_arity.entry(body.fixed).or_default().push(class);
            }
        }
        let fallback = if self.open {
            // A foreign callback consumes its written signature's positions.
            written_arity
        } else {
            by_arity
                .last_key_value()
                .map_or(written_arity, |(&arity, _)| arity)
        };
        by_arity.remove(&fallback);
        PositionalCall {
            slot,
            fallback,
            by_arity,
        }
    }
}

fn site_targets(
    program: &Program,
    arrivals: &Arrivals,
    by_name: &FxHashMap<String, usize>,
    layouts: &FxHashMap<TypeId, usize>,
) -> FxHashMap<(usize, ValueId), Targets> {
    let sites = arrivals.uniform_sites.iter().filter_map(|site| {
        let &at = by_name.get(&site.function)?;
        positional_slot(program, &program.funcs[at], site.answered)?;
        Some((at, site.answered))
    });
    let mut exact = crate::hir::class_sets::closure_targets(program, sites.clone());
    // Field dispatch can also resolve a receiver read from a field whose
    // writers agree on a single class.
    let fields = crate::hir::fields::called_closure_classes(program);
    sites
        .filter_map(|site @ (at, call)| {
            let classes = exact
                .remove(&site)
                .or_else(|| fields.get(&(at, call.0 as usize)).map(|&class| vec![class]))?;
            let known = classes
                .iter()
                .map(|class| layouts.get(class).copied())
                .collect::<Option<_>>()?;
            Some((site, Targets { known, open: false }))
        })
        .collect()
}

fn target_groups(
    program: &Program,
    arrivals: &Arrivals,
    entries: &[SignatureEntry],
    index: &FxHashMap<TypeId, usize>,
) -> Vec<Targets> {
    let mut groups = vec![Targets::default(); program.layouts.len()];
    for (at, layout) in program.layouts.iter().enumerate() {
        if layout
            .types
            .iter()
            .any(|ty| crate::hir::has_a_closure_body(*ty))
        {
            groups[at].known.insert(at);
            if let Some(base) = layout.base.and_then(|base| index.get(&base)) {
                groups[*base].known.insert(at);
            }
        }
    }
    for arrival in &arrivals.at_signature {
        if let (Some(&closure), Some(&signature)) =
            (index.get(&arrival.closure), index.get(&arrival.signature))
        {
            groups[signature].known.insert(closure);
        }
    }
    let mut successors = vec![BTreeSet::new(); groups.len()];
    for (from, to) in &arrivals.opaque_arrivals {
        let Some(&to) = index.get(to) else {
            continue;
        };
        match index.get(from).copied() {
            Some(from) if groups[from].known.contains(&from) => {
                groups[to].known.insert(from);
            }
            Some(from) if from == to => {}
            Some(from) if super::is_signature_name(&program.layouts[from].name) => {
                successors[from].insert(to);
            }
            _ => groups[to].open = true,
        }
    }
    for (from, to) in &arrivals.signature_flows {
        if let (Some(&from), Some(&to)) = (index.get(from), index.get(to))
            && from != to
        {
            successors[from].insert(to);
        }
    }
    for entry in entries {
        if let Some(source) = entry.source {
            if source != entry.signature {
                successors[source].insert(entry.signature);
            }
        } else {
            groups[entry.signature].open = true;
        }
    }
    let mut pending = VecDeque::new();
    let mut queued = vec![false; groups.len()];
    for (at, group) in groups.iter().enumerate() {
        if !successors[at].is_empty() && (group.open || !group.known.is_empty()) {
            queued[at] = true;
            pending.push_back(at);
        }
    }
    while let Some(from) = pending.pop_front() {
        queued[from] = false;
        let incoming = groups[from].clone();
        for &to in &successors[from] {
            let destination = &mut groups[to];
            let previous = (destination.known.len(), destination.open);
            destination.known.extend(incoming.known.iter().copied());
            destination.open |= incoming.open;
            if previous != (destination.known.len(), destination.open)
                && !successors[to].is_empty()
                && !queued[to]
            {
                queued[to] = true;
                pending.push_back(to);
            }
        }
    }
    groups
}

#[derive(Clone)]
struct BodyShape {
    fixed: usize,
    rest: Option<HirType>,
    empty_number: bool,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
enum ArgumentCount {
    #[default]
    Unobserved,
    First,
    All,
}

impl ArgumentCount {
    fn after_prefix(self, positions: usize) -> Self {
        if positions > 0 && self == Self::First {
            Self::Unobserved
        } else {
            self
        }
    }
}

fn opaque_argument_count(bodies: &[ArgumentCount], callable: &BTreeSet<usize>) -> ArgumentCount {
    callable
        .iter()
        .map(|&at| bodies[at])
        .max()
        .unwrap_or_default()
}

fn forward_argument_counts(
    bodies: &mut [ArgumentCount],
    bound: &BoundEntries,
    callable: &BTreeSet<usize>,
) -> ArgumentCount {
    loop {
        let opaque = opaque_argument_count(bodies, callable);
        let mut changed = false;
        for (&(at, _), forward) in bound {
            let count = forward
                .targets
                .argument_count(bodies, opaque)
                .after_prefix(forward.bound.len());
            if count > bodies[at] {
                bodies[at] = count;
                changed = true;
            }
        }
        if !changed {
            return opaque;
        }
    }
}

fn shape_of(body: &Func, empty_number: bool) -> BodyShape {
    let params = body.params.get(1..).unwrap_or_default();
    let rest = params
        .last()
        .filter(|param| param.shape == ParamShape::Rest);
    BodyShape {
        fixed: params.len() - usize::from(rest.is_some()),
        rest: rest.map(|param| param.ty.clone()),
        empty_number,
    }
}

fn supplied_classes(
    program: &Program,
    group: &Targets,
    callable: &BTreeSet<usize>,
    needs_supplied: impl Fn(&usize) -> bool,
) -> Vec<TypeId> {
    group
        .known
        .iter()
        .chain(callable.iter().filter(|_| group.open))
        .filter(|at| needs_supplied(at))
        .filter_map(|&at| closure_class(program, at))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn closure_class(program: &Program, at: usize) -> Option<TypeId> {
    program.layouts[at]
        .types
        .iter()
        .copied()
        .find(|ty| crate::hir::has_a_closure_body(*ty))
}

fn body_shapes(
    program: &Program,
    by_name: &FxHashMap<String, usize>,
    slot: u32,
    number: Option<TypeId>,
) -> Vec<Option<BodyShape>> {
    program
        .layouts
        .iter()
        .map(|layout| {
            let name = layout.methods.get(&slot)?;
            let empty_number = number.is_some_and(|ty| layout.types.contains(&ty));
            Some(shape_of(&program.funcs[*by_name.get(name)?], empty_number))
        })
        .collect()
}

#[derive(Clone)]
struct Forward {
    signature: usize,
    original: u32,
    targets: Targets,
    bound: Vec<Absent>,
}

type BoundEntries = FxHashMap<(usize, u32), Forward>;

fn bound_entries(
    program: &Program,
    arrivals: &Arrivals,
    by_name: &FxHashMap<String, usize>,
    layouts: &FxHashMap<TypeId, usize>,
    targets: &FxHashMap<(usize, ValueId), Targets>,
    groups: &[Targets],
) -> BoundEntries {
    let mut bound = BoundEntries::default();
    for site in &arrivals.uniform_sites {
        let (Some(retained), Some(&function), Some(&signature)) = (
            site.bound_prefix,
            by_name.get(&site.function),
            layouts.get(&site.signature),
        ) else {
            continue;
        };
        let func = &program.funcs[function];
        let Some(HirType::Managed(ManagedType::Object(class))) = func.params.first().map(|p| &p.ty)
        else {
            continue;
        };
        let (Some(original), Some(&at)) = (
            positional_slot(program, func, site.answered),
            layouts.get(class),
        ) else {
            continue;
        };
        let bound_args = site.supplied_args()[UNIFORM_ARGUMENTS..UNIFORM_ARGUMENTS + retained]
            .iter()
            .map(|value| match func.values[value.0 as usize].kind {
                OpKind::Erase { absent, .. } => absent,
                _ => Absent::Impossible,
            })
            .collect();
        bound.insert(
            (at, original),
            Forward {
                signature,
                original,
                targets: targets
                    .get(&(function, site.answered))
                    .unwrap_or(&groups[signature])
                    .clone(),
                bound: bound_args,
            },
        );
    }
    if let (Some(slot), Some(raising)) = (program.erased_call_slot, program.raising_call_slot) {
        for (at, layout) in program.layouts.iter().enumerate() {
            if layout.methods.get(&slot) == layout.methods.get(&raising)
                && let Some(ordinary) = bound.get(&(at, slot)).cloned()
            {
                bound.insert((at, raising), ordinary);
            }
        }
    }
    bound
}

struct Variant {
    slot: u32,
    original: u32,
    shape: SuppliedShape,
    layouts: BTreeSet<usize>,
    forwarded: FxHashMap<usize, (u32, bool)>,
}

struct Variants {
    first_slot: usize,
    indices: FxHashMap<(u32, SuppliedShape), usize>,
    entries: Vec<Variant>,
}

impl Variants {
    fn slot(
        &mut self,
        original: u32,
        mut shape: SuppliedShape,
        signature: usize,
        group: &Targets,
        callable: &BTreeSet<usize>,
    ) -> u32 {
        if shape.packed {
            // A packed prefix carries its live length. Sharing its descriptor
            // also bounds the variants of a recursive chain of binds.
            shape.positions = MAX_INLINE_ARGUMENTS + 1 - usize::from(shape.spread.is_some());
        }
        let next = self.entries.len();
        let at = *self
            .indices
            .entry((original, shape.clone()))
            .or_insert(next);
        if at == next {
            self.entries.push(Variant {
                slot: u32::try_from(self.first_slot + at).expect("dispatch slot count fits in u32"),
                original,
                shape,
                layouts: BTreeSet::new(),
                forwarded: FxHashMap::default(),
            });
        }
        let variant = &mut self.entries[at];
        variant.layouts.insert(signature);
        variant.layouts.extend(group.known.iter().copied());
        if group.open {
            variant.layouts.extend(callable.iter().copied());
        }
        variant.slot
    }

    fn forward(&mut self, bound: &BoundEntries, callable: &BTreeSet<usize>) {
        if bound.is_empty() {
            return;
        }
        loop {
            let pending: Vec<_> = self
                .entries
                .iter()
                .enumerate()
                .flat_map(|(index, variant)| {
                    variant.layouts.iter().filter_map(move |&at| {
                        let forward = bound.get(&(at, variant.original))?;
                        if variant.forwarded.contains_key(&at) {
                            return None;
                        }
                        let mut shape = variant.shape.clone();
                        shape.positions += forward.bound.len();
                        shape.packed |= shape.positions + usize::from(shape.spread.is_some())
                            > MAX_INLINE_ARGUMENTS;
                        Some((index, at, forward, shape))
                    })
                })
                .collect();
            if pending.is_empty() {
                return;
            }
            for (index, at, forward, shape) in pending {
                let packed = shape.packed;
                let slot = self.slot(
                    forward.original,
                    shape,
                    forward.signature,
                    &forward.targets,
                    callable,
                );
                self.entries[index].forwarded.insert(at, (slot, packed));
            }
        }
    }
}

#[derive(Default)]
struct PositionalSpreads(FxHashMap<(usize, PositionalCall, SuppliedShape), String>);

impl PositionalSpreads {
    /// A fixed-target group keeps its positional dispatch even when the caller
    /// spelled the inputs as a spread through a variadic signature.
    fn adapter(
        &mut self,
        snapshot: &LoweringSnapshot<'_>,
        program: &mut Program,
        by_name: &FxHashMap<String, usize>,
        signature: usize,
        call: PositionalCall,
        shape: SuppliedShape,
    ) -> Option<String> {
        let next = self.0.len();
        let slot = call.slot;
        let key = (signature, call, shape);
        if let Some(name) = self.0.get(&key) {
            return Some(name.clone());
        }
        let layout = &program.layouts[signature];
        let name = format!("{}##positional_spread{next}", layout.name);
        let entry = &program.funcs[*by_name.get(layout.methods.get(&slot)?)?];
        let width = entry.params.len().saturating_sub(UNIFORM_ARGUMENTS);
        let mut builder = FuncBuilder::probe(snapshot);
        let fixed = key.1.widest().min(width);
        let adapter = builder.supplied_entry(
            name.clone(),
            entry,
            (fixed, None, false),
            &key.2,
            Some(&key.1),
        )?;
        program.funcs.push(adapter);
        self.0.insert(key, name.clone());
        Some(name)
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "plan and publish the variants from one layout inventory"
)]
pub(super) fn select(
    snapshot: &LoweringSnapshot<'_>,
    arrivals: &Arrivals,
    entries: &[SignatureEntry],
    program: &mut Program,
    first_slot: usize,
    number: Option<TypeId>,
) -> BTreeSet<usize> {
    let Some(written_slot) = program.closure_slot else {
        return BTreeSet::new();
    };
    let by_name: FxHashMap<_, _> = program
        .funcs
        .iter()
        .enumerate()
        .map(|(at, func)| (func.name.clone(), at))
        .collect();
    let layouts: FxHashMap<_, _> = program
        .layouts
        .iter()
        .enumerate()
        .flat_map(|(at, layout)| layout.types.iter().map(move |ty| (*ty, at)))
        .collect();
    let bodies = body_shapes(program, &by_name, written_slot, number);
    let groups = target_groups(program, arrivals, entries, &layouts);
    let callable: BTreeSet<_> = groups
        .iter()
        .enumerate()
        .filter_map(|(at, group)| group.known.contains(&at).then_some(at))
        .collect();
    let mut argument_counts: Vec<_> = bodies
        .iter()
        .map(|body| match body {
            Some(body) if body.rest.is_some() => ArgumentCount::All,
            Some(body) if body.empty_number => ArgumentCount::First,
            _ => ArgumentCount::Unobserved,
        })
        .collect();
    // Opaque arrivals can hide any compiled rest body. With no such body,
    // fixed-arity foreign callbacks can use their existing positional entry.
    let opaque = opaque_argument_count(&argument_counts, &callable);
    let has_tuples = arrivals
        .uniform_sites
        .iter()
        .any(|site| site.tuple_absences.is_some());
    let site_targets = if opaque != ArgumentCount::Unobserved || has_tuples {
        site_targets(program, arrivals, &by_name, &layouts)
    } else {
        FxHashMap::default()
    };
    let mut bound = if argument_counts
        .iter()
        .any(|count| *count != ArgumentCount::Unobserved)
    {
        bound_entries(
            program,
            arrivals,
            &by_name,
            &layouts,
            &site_targets,
            &groups,
        )
    } else {
        BoundEntries::default()
    };
    let opaque = forward_argument_counts(&mut argument_counts, &bound, &callable);
    bound.retain(|&(at, _), _| argument_counts[at] != ArgumentCount::Unobserved);
    // A bound body looks fixed to the typed-entry optimizer. Keep its
    // signatures uniform when it forwards to an array-rest body.
    let forwarding_layouts: BTreeSet<_> = bound.keys().map(|&(at, _)| at).collect();
    let untyped = groups
        .iter()
        .enumerate()
        .filter_map(|(at, group)| {
            group
                .needs_supplied_entry(|at| forwarding_layouts.contains(at), false)
                .then_some(at)
        })
        .collect();
    let mut variants = Variants {
        first_slot,
        indices: FxHashMap::default(),
        entries: Vec::new(),
    };
    let mut positional_spreads = PositionalSpreads::default();
    for site in &arrivals.uniform_sites {
        let (Some(&function), Some(&signature)) =
            (by_name.get(&site.function), layouts.get(&site.signature))
        else {
            continue;
        };
        let group = site_targets
            .get(&(function, site.answered))
            .unwrap_or(&groups[signature]);
        let positions =
            site.supplied_args().len() - UNIFORM_ARGUMENTS - usize::from(site.spread.is_some());
        let supplied = group
            .argument_count(&argument_counts, opaque)
            .after_prefix(positions)
            != ArgumentCount::Unobserved;
        if !supplied && site.written_when_fixed {
            use_written_call(&mut program.funcs[function], site);
            continue;
        }
        if !supplied && site.spread.is_none() {
            continue;
        }
        let func = &program.funcs[function];
        let Some(original) = positional_slot(program, func, site.answered) else {
            continue;
        };
        let shape = shape_at(site, func);
        if !supplied {
            let call = group.positional_call(program, &bodies, &callable, signature, original);
            if shape.packed || call.widest() <= shape.positions {
                continue;
            }
            if let Some(name) =
                positional_spreads.adapter(snapshot, program, &by_name, signature, call, shape)
            {
                use_positional_adapter(&mut program.funcs[function], site, name);
            }
            continue;
        }
        let packed = shape.packed;
        let slot = variants.slot(original, shape, signature, group, &callable);
        if packed {
            let classes = supplied_classes(program, group, &callable, |&at| {
                argument_counts[at].after_prefix(positions) != ArgumentCount::Unobserved
            });
            dispatch_supplied(&mut program.funcs[function], site, slot, classes);
            continue;
        }
        take_supplied_call(&mut program.funcs[function], site, slot);
    }
    let mut readers = FxHashMap::default();
    variants.forward(&bound, &callable);
    for variant in variants.entries {
        publish(
            snapshot,
            program,
            &by_name,
            &bodies,
            variant,
            &mut readers,
            &bound,
        );
    }
    // Every class whose supplied entry observes how many arguments arrived:
    // an array-rest body, or a bound wrapper that can reach one. A positional
    // entry pads to its width, so none of these may be recovered to it.
    program.supplied_count_observers = argument_counts
        .iter()
        .enumerate()
        .filter(|&(_, count)| *count != ArgumentCount::Unobserved)
        .flat_map(|(at, _)| program.layouts[at].types.iter().copied())
        .collect();
    untyped
}

fn use_written_call(func: &mut Func, site: &UniformSite) {
    let at = if site.ty == HirType::Never {
        site.answered
    } else {
        site.value
    };
    if at != site.answered {
        func.values[site.answered.0 as usize].kind = OpKind::ConstUndefined;
    }
    let answer = &mut func.values[at.0 as usize];
    answer.kind = site.written.clone();
    answer.ty = site.ty.clone();
}

fn use_positional_adapter(func: &mut Func, site: &UniformSite, name: String) {
    let mut args = site.supplied_args().to_vec();
    args.swap(0, super::super::UNIFORM_THIS);
    func.values[site.answered.0 as usize].kind = OpKind::Call {
        callee: Callee::Direct(name),
        args,
        frame: None,
    };
}

fn take_supplied_call(func: &mut Func, site: &UniformSite, slot: u32) {
    let mut supplied = site.supplied.clone();
    let OpKind::Call { callee, .. } = &mut supplied else {
        unreachable!("the supplied form records a call");
    };
    *callee = Callee::Closure { slot };
    func.values[site.answered.0 as usize].kind = supplied;
}

/// A wide call packs its supplied sequence only on the rest arm.
fn dispatch_supplied(func: &mut Func, site: &UniformSite, slot: u32, classes: Vec<TypeId>) {
    let call = site.answered;
    let Some((block, index)) = func.blocks.iter().enumerate().find_map(|(block, body)| {
        body.ops
            .iter()
            .position(|&id| id == call)
            .map(|at| (block, at))
    }) else {
        return;
    };
    let op = func.values[call.0 as usize].clone();
    let push = |func: &mut Func, kind, ty| {
        let id = ValueId(u32::try_from(func.values.len()).expect("HIR value count"));
        func.values.push(Op {
            kind,
            ty,
            origin: op.origin.clone(),
        });
        id
    };
    let rest = BlockId(u32::try_from(func.blocks.len()).expect("HIR block count"));
    let fixed = BlockId(rest.0 + 1);
    let join = BlockId(rest.0 + 2);
    let subject = push(
        func,
        OpKind::Erase {
            value: site.supplied_args()[0],
            absent: Absent::Impossible,
            slots: Absent::Impossible,
        },
        HirType::Erased,
    );
    let cond = push(
        func,
        OpKind::InstanceOf {
            value: subject,
            classes,
            test: ClassTest::Class,
        },
        HirType::Bool,
    );
    let head = &mut func.blocks[block];
    let after = head.ops.split_off(index + 1);
    head.ops.pop();
    head.ops.extend([subject, cond]);
    let terminator = std::mem::replace(
        &mut head.terminator,
        Terminator::Branch {
            cond,
            then_target: rest,
            then_args: Vec::new(),
            else_target: fixed,
            else_args: Vec::new(),
        },
    );

    let mut ops = Vec::new();
    let mut emit = |kind, ty| {
        let id = push(func, kind, ty);
        ops.push(id);
        id
    };
    let supplied = site.supplied_args();
    let args = pack_arguments(supplied, site.spread.is_some(), &mut emit);
    let answered = emit(
        OpKind::Call {
            callee: Callee::Closure { slot },
            args,
            frame: None,
        },
        op.ty.clone(),
    );
    let arm = |ops, answered| Block {
        params: Vec::new(),
        ops,
        terminator: Terminator::Jump {
            target: join,
            args: vec![answered],
        },
    };
    func.blocks.push(arm(ops, answered));
    let answered = push(func, op.kind, op.ty);
    func.blocks.push(arm(vec![answered], answered));
    func.values[call.0 as usize].kind = OpKind::BlockParam(0);
    func.blocks.push(Block {
        params: vec![call],
        ops: after,
        terminator,
    });
}

fn pack_arguments(
    supplied: &[ValueId],
    spread: bool,
    emit: &mut impl FnMut(OpKind, HirType) -> ValueId,
) -> Vec<ValueId> {
    let (prefix, tail) = supplied.split_at(UNIFORM_ARGUMENTS);
    let (positions, trailing) = tail.split_at(tail.len() - usize::from(spread));
    #[allow(clippy::cast_precision_loss)]
    let length = emit(OpKind::ConstFloat(positions.len() as f64), HirType::NUMBER);
    let packed = super::arguments::gather_positions(
        packed_arguments_type(),
        length,
        positions.iter().copied(),
        emit,
    );
    prefix
        .iter()
        .copied()
        .chain([packed])
        .chain(trailing.iter().copied())
        .collect()
}

fn publish(
    snapshot: &LoweringSnapshot<'_>,
    program: &mut Program,
    by_name: &FxHashMap<String, usize>,
    bodies: &[Option<BodyShape>],
    variant: Variant,
    readers: &mut FxHashMap<(HirType, SpreadAbsence, Vec<Absent>), String>,
    bound: &BoundEntries,
) {
    let source = if variant.shape.packed {
        Some((
            0,
            packed_arguments_type(),
            SpreadAbsence::Uniform(Absent::Impossible),
        ))
    } else {
        variant
            .shape
            .spread
            .as_ref()
            .map(|(ty, absence)| (variant.shape.positions, ty.clone(), *absence))
    };
    let array_reader = source.and_then(|(first, ty, absent)| {
        let tuple = if variant.shape.packed {
            Vec::new()
        } else {
            variant.shape.tuple_absences.clone().unwrap_or_default()
        };
        let key = (ty, absent, tuple);
        let name = if let Some(name) = readers.get(&key) {
            name.clone()
        } else {
            let name = format!("module##supplied_position{}", readers.len());
            let mut builder = FuncBuilder::probe(snapshot);
            let origin = &program.funcs.first()?.origin;
            let reader =
                builder.supplied_spread_reader(name.clone(), &key.0, key.1, &key.2, origin)?;
            readers.insert(key, name.clone());
            program.funcs.push(reader);
            name
        };
        Some((first, name))
    });
    program.supplied_call_slots.insert(
        variant.slot,
        SuppliedCall {
            original_slot: variant.original,
            spread: variant.shape.spread.is_some() || variant.shape.packed,
            array_reader,
        },
    );
    let member = program
        .supplied_call_member(variant.slot)
        .expect("published uniform slot");
    for at in variant.layouts {
        let layout = &mut program.layouts[at];
        let Some(entry) = layout
            .methods
            .get(&variant.original)
            .and_then(|name| by_name.get(name))
            .map(|&at| &program.funcs[at])
        else {
            continue;
        };
        let width = entry.params.len().saturating_sub(UNIFORM_ARGUMENTS);
        let shape = bodies[at].as_ref();
        let fixed = shape.map_or(width, |shape| shape.fixed.min(width));
        let rest = shape
            .and_then(|shape| shape.rest.as_ref())
            .filter(|_| fixed < width);
        let name = format!("{}#{member}", layout.name);
        let mut builder = FuncBuilder::probe(snapshot);
        let function = if let Some(&route) = variant.forwarded.get(&at) {
            let forward = &bound[&(at, variant.original)];
            builder.supplied_bound_entry(
                name.clone(),
                entry,
                &variant.shape,
                &layout.fields,
                &forward.bound,
                route,
            )
        } else {
            let empty_number = shape.is_some_and(|shape| shape.empty_number);
            builder.supplied_entry(
                name.clone(),
                entry,
                (fixed, rest, empty_number),
                &variant.shape,
                None,
            )
        };
        if let Some(function) = function {
            layout.methods.insert(variant.slot, name);
            program.funcs.push(function);
        }
    }
}
