//! Module-scope bindings that evaluation does not assign, because the statement
//! that would have was refused, and what becomes of the code that reads them.
//!
//! The rule is `docs/language/boundaries.md`, "A refused statement at module
//! scope". No read of an unset binding is ever compiled: a function holding one
//! is refused, and a statement holding one is cut, or stops the program by name
//! where the program is all there is to run.

use nts_diagnostics::Location;
use nts_semantic_schema::Origin;
use rustc_hash::{FxHashMap, FxHashSet};

use super::{
    Callee, Doom, Func, OpKind, Terminator, TypeId, ValueId, dce, has_a_closure_body,
    held_functions::{self, Fate, Held, Uses},
    lower, operands_of, reachable, refused,
};

/// Why a binding is not what the program would have computed, and from where.
#[derive(Debug, Clone)]
pub struct Stale {
    /// The refusal that cost it its assignment, in the refusal's own words.
    pub reason: String,
    /// The top-level statement that evaluation skips, where that is known. Until
    /// evaluation reaches it, the binding holds what the program says it does.
    pub from: Option<Location>,
}

/// Bindings foreseen to end up without a value the program can use.
#[derive(Debug, Default)]
pub(super) struct Bindings {
    /// Those evaluation will not assign.
    pub(super) assigned_nowhere: FxHashSet<u32>,
    /// Those that will hold a refused function ([`super::held_functions`]).
    pub(super) held: FxHashSet<u32>,
}

impl Bindings {
    pub(super) fn extend(&mut self, more: Self) {
        self.assigned_nowhere.extend(more.assigned_nowhere);
        self.held.extend(more.held);
    }
}

/// The bindings a round treats as unset.
#[derive(Debug, Default)]
pub(super) struct Unset {
    globals: FxHashSet<u32>,
    /// Those holding a refused function: set for module evaluation, which keeps
    /// it, and not for a function, which is refused for reading one as it is for
    /// making one.
    held: FxHashSet<u32>,
    from: FxHashMap<u32, Location>,
}

impl Unset {
    /// What evaluation does not assign, and `more`.
    pub(super) fn of(lowered: &lower::Lowered, more: &Bindings) -> Self {
        let mut globals = super::unwritten_globals(lowered);
        globals.extend(&more.assigned_nowhere);
        let refused = super::uncallable_closures(lowered, &super::present_names(lowered));
        let mut held = Held::of(lowered, &refused).bindings;
        held.extend(&more.held);
        Self {
            held,
            ..Self::made_of(lowered, globals)
        }
    }

    /// Only what a skipped or cut statement would have assigned.
    pub(super) fn stale(lowered: &lower::Lowered) -> Self {
        Self::made_of(lowered, lowered.stale_globals.keys().copied().collect())
    }

    fn made_of(lowered: &lower::Lowered, globals: FxHashSet<u32>) -> Self {
        let from = lowered
            .stale_globals
            .iter()
            .filter_map(|(&global, stale)| Some((global, stale.from?)))
            .collect();
        Self {
            globals,
            held: FxHashSet::default(),
            from,
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.globals.is_empty() && self.held.is_empty()
    }

    /// Whether `global` is assigned, and only a function it holds is gone.
    pub(super) fn holds_a_refused_function(&self, global: u32) -> bool {
        self.held.contains(&global) && !self.globals.contains(&global)
    }

    /// Whether a function still reads one of these.
    pub(super) fn read_in_a_function(&self, lowered: &lower::Lowered) -> bool {
        !self.is_empty()
            && lowered
                .program
                .funcs
                .iter()
                .any(|func| func.name != lower::MODULE_INIT && self.read_in(func).is_some())
    }

    /// Whether a read of `global` in the function `reader` finds it unset.
    ///
    /// Module evaluation runs its statements in the order they are written, so
    /// one that stands before the skipped statement in its file still reads the
    /// right value. A function can be called from anywhere, so it never does.
    pub(super) fn reads(&self, reader: &str, global: u32, origin: &Origin) -> bool {
        if reader != lower::MODULE_INIT && self.held.contains(&global) {
            return true;
        }
        self.globals.contains(&global)
            && !(reader == lower::MODULE_INIT
                && origin.generated.is_none()
                && self.from.get(&global).is_some_and(|cut| {
                    cut.file == origin.location.file && origin.location.span.end <= cut.span.start
                }))
    }

    /// The first read of an unset binding `func` still holds.
    pub(super) fn read_in(&self, func: &Func) -> Option<(u32, Origin)> {
        func.blocks
            .iter()
            .flat_map(|block| &block.ops)
            .find_map(|&value| {
                let op = func.value(value);
                match op.kind {
                    OpKind::GlobalGet(at) if self.reads(&func.name, at, &op.origin) => {
                        Some((at, op.origin.clone()))
                    }
                    _ => None,
                }
            })
    }
}

/// The object that `value` is part of making, for a store or a call written
/// inside the expression that makes it: an element of `[t]`, a property of
/// `{ a: t }`, the constructor call of `new T(t)`.
fn completes(func: &Func, value: ValueId) -> Option<ValueId> {
    let op = func.value(value);
    if !dce::has_effects(op) {
        return None;
    }
    let object = operands_of(&op.kind).first().copied()?;
    let maker = func.value(object);
    let within = |outer: Location, inner: Location| {
        outer.file == inner.file
            && outer.span.start <= inner.span.start
            && inner.span.end <= outer.span.end
    };
    let allocates = matches!(
        maker.kind,
        OpKind::ObjectNew { .. }
            | OpKind::ArrayNew { .. }
            | OpKind::Call {
                callee: Callee::External(_),
                ..
            }
    );
    (allocates && within(maker.origin.location, op.origin.location)).then_some(object)
}

/// The object that goes with `value`, a lost store or call that was part of
/// making it.
///
/// Half made it would hold a null that nothing marks: kept, `const o = { a: t }`
/// was a SIGSEGV at `o.a`. A refused function is not such a part: it is a value,
/// which the object holds ([`super::held_functions`]).
pub(super) fn unmakes(
    func: &Func,
    value: ValueId,
    lost: impl Fn(ValueId) -> bool,
) -> Option<ValueId> {
    let made = completes(func, value)?;
    let op = func.value(value);
    let constructs = matches!(
        &op.kind,
        OpKind::Call {
            callee: Callee::Direct(_),
            ..
        }
    );
    let unmade = constructs
        || operands_of(&op.kind)
            .into_iter()
            .any(|part| part != made && lost(part));
    unmade.then_some(made)
}

/// Something the program loses, still to be followed to what needs it.
enum Lost {
    Binding(u32),
    Function(usize),
    /// A value of module evaluation.
    Value(ValueId),
}

/// Who needs what, over the operations blocks still hold.
#[derive(Default)]
struct Needs<'a> {
    readers: FxHashMap<u32, Vec<usize>>,
    callers: FxHashMap<&'a str, Vec<usize>>,
    makers: FxHashMap<TypeId, Vec<usize>>,
    /// Closure classes, by the method each cannot be made without.
    closures: FxHashMap<&'a str, Vec<TypeId>>,
    evaluation: Evaluation<'a>,
}

/// The same questions of module evaluation, whose statements are lost one by one.
#[derive(Default)]
struct Evaluation<'a> {
    reads: FxHashMap<u32, Vec<ValueId>>,
    calls: FxHashMap<&'a str, Vec<ValueId>>,
    makes: FxHashMap<TypeId, Vec<ValueId>>,
    uses: FxHashMap<ValueId, Vec<ValueId>>,
}

impl<'a> Needs<'a> {
    fn of(lowered: &'a lower::Lowered) -> Self {
        let mut needs = Self::default();
        for (at, func) in lowered.program.funcs.iter().enumerate() {
            let evaluates = func.name == lower::MODULE_INIT;
            for &value in func.blocks.iter().flat_map(|block| &block.ops) {
                let op = func.value(value);
                if evaluates {
                    needs.evaluation.note(value, op);
                    continue;
                }
                match &op.kind {
                    OpKind::GlobalGet(global) => needs.readers.entry(*global).or_default().push(at),
                    // A call a source `catch` owns becomes a stop of its own,
                    // and its function stays.
                    OpKind::Call {
                        callee: Callee::Direct(name),
                        ..
                    } if !lower::catch_calls::owns(lowered, &func.name, value) => {
                        needs.callers.entry(name).or_default().push(at);
                    }
                    _ => {}
                }
                if let Some(ty) = held_functions::made(op) {
                    needs.makers.entry(ty).or_default().push(at);
                }
            }
        }
        for layout in &lowered.program.layouts {
            for method in layout.methods.values() {
                let closures = layout.types.iter().filter(|ty| has_a_closure_body(**ty));
                needs.closures.entry(method).or_default().extend(closures);
            }
        }
        needs
    }
}

impl<'a> Evaluation<'a> {
    fn note(&mut self, value: ValueId, op: &'a super::Op) {
        match &op.kind {
            OpKind::GlobalGet(global) => self.reads.entry(*global).or_default().push(value),
            OpKind::Call {
                callee: Callee::Direct(name),
                ..
            } => self.calls.entry(name).or_default().push(value),
            _ => {}
        }
        if let Some(ty) = held_functions::made(op) {
            self.makes.entry(ty).or_default().push(value);
        }
        for operand in operands_of(&op.kind) {
            self.uses.entry(operand).or_default().push(value);
        }
    }
}

/// Every binding that ends up unset once `unset` is.
///
/// Refusing a function can unset another binding: `const say = () => t` is an
/// assignment of a closure, and evaluation loses it when `t` is unset and the
/// closure's body is refused. `two`, which calls `say`, was compiled and
/// followed the null `say` held (#1955).
///
/// A worklist over who needs what, so a chain of such bindings costs its length.
/// It foresees only what the passes that cut and refuse are certain to do; they
/// run once on its answer, and [`super::drop_readers_of_unwritten_globals`] asks
/// again about anything they lost beyond it.
pub(super) fn all_unset(lowered: &lower::Lowered) -> Bindings {
    let unset = Unset::of(lowered, &Bindings::default());
    if unset.is_empty() {
        return Bindings::default();
    }
    let funcs = &lowered.program.funcs;
    let init = funcs.iter().find(|func| func.name == lower::MODULE_INIT);
    let needs = Needs::of(lowered);
    let mut functions = FxHashSet::default();
    let mut lost: Vec<Lost> = unset.globals.iter().copied().map(Lost::Binding).collect();
    let mut bindings = Bindings {
        assigned_nowhere: unset.globals.clone(),
        held: unset.held.clone(),
    };
    for global in &unset.held {
        lost.extend(gone(&mut functions, needs.readers.get(global)));
    }
    let uses = init.map(Uses::collect).unwrap_or_default();
    // A function evaluation makes, refused: what is lost with it.
    let refused = |value: ValueId| {
        init.map_or_else(Fate::default, |init| {
            let stops = |op: &super::Op| held_functions::may_stop_at(lowered, op);
            held_functions::fate(init, &uses, value, stops)
        })
    };
    let mut values = FxHashSet::default();
    let mut kept = FxHashSet::default();
    while let Some(next) = lost.pop() {
        match next {
            Lost::Binding(global) => {
                lost.extend(gone(&mut functions, needs.readers.get(&global)));
                let reads = needs.evaluation.reads.get(&global).into_iter().flatten();
                lost.extend(
                    reads
                        .filter(|value| {
                            init.is_some_and(|init| {
                                !unset.globals.contains(&global)
                                    || unset.reads(&init.name, global, &init.value(**value).origin)
                            })
                        })
                        .map(|value| Lost::Value(*value)),
                );
            }
            Lost::Function(at) => {
                let name = funcs[at].name.as_str();
                lost.extend(gone(&mut functions, needs.callers.get(name)));
                // A call of a function's own body stops the program where it may.
                let function = needs.closures.get(name).is_some_and(|ty| !ty.is_empty());
                let calls = needs.evaluation.calls.get(name).into_iter().flatten();
                lost.extend(
                    calls
                        .filter(|call| {
                            !function
                                || !init.is_some_and(|init| {
                                    held_functions::may_stop_at(lowered, init.value(**call))
                                })
                        })
                        .map(|call| Lost::Value(*call)),
                );
                for ty in needs.closures.get(name).into_iter().flatten() {
                    lost.extend(gone(&mut functions, needs.makers.get(ty)));
                    for &made in needs.evaluation.makes.get(ty).into_iter().flatten() {
                        if !kept.insert(made) {
                            continue;
                        }
                        let fate = refused(made);
                        lost.extend(fate.lost.into_iter().map(Lost::Value));
                        if !fate.held {
                            lost.push(Lost::Value(made));
                        }
                        for global in fate.bindings {
                            if bindings.held.insert(global) {
                                lost.extend(gone(&mut functions, needs.readers.get(&global)));
                            }
                        }
                    }
                }
            }
            Lost::Value(value) => {
                let Some(init) = init.filter(|_| values.insert(value)) else {
                    continue;
                };
                if let OpKind::GlobalSet { global, .. } = init.value(value).kind
                    && bindings.assigned_nowhere.insert(global)
                {
                    lost.push(Lost::Binding(global));
                }
                // Asked again of what `value` is part of: its other parts may
                // have been lost before.
                let parts = needs.evaluation.uses.get(&value).into_iter().flatten();
                lost.extend(
                    parts
                        .chain([&value])
                        .filter_map(|part| unmakes(init, *part, |at| values.contains(&at)))
                        // One that keeps a function without what it captured
                        // is the next round's to find.
                        .filter(|made| {
                            held_functions::made(init.value(*made)).is_none()
                                || !kept.contains(made) && !refused(*made).held
                        })
                        .map(Lost::Value),
                );
                lost.extend(values_of(needs.evaluation.uses.get(&value)));
            }
        }
    }
    bindings
}

fn gone(functions: &mut FxHashSet<usize>, needing: Option<&Vec<usize>>) -> Vec<Lost> {
    needing
        .into_iter()
        .flatten()
        .filter(|at| functions.insert(**at))
        .map(|at| Lost::Function(*at))
        .collect()
}

fn values_of(needing: Option<&Vec<ValueId>>) -> impl Iterator<Item = Lost> + '_ {
    needing.into_iter().flatten().copied().map(Lost::Value)
}

/// Where module evaluation stops by name rather than going on without a
/// statement.
#[derive(Debug, Default)]
pub(super) struct Stops {
    /// The reads to stop at, with the binding each reads.
    pub(super) reads: Vec<(ValueId, u32)>,
    /// The effects those reads would have reached.
    pub(super) effects: FxHashSet<ValueId>,
    /// One effect for each stopped statement that calls nothing, with its
    /// binding: a store, which no report of a lost call names.
    pub(super) stores: Vec<(ValueId, u32)>,
}

/// Whether a cut statement of `lowered` may stop the program at all: only an
/// executable's evaluation is the whole of what it runs. A library or an addon
/// lives in another program, and what it exports may not need the binding.
pub(super) fn runs_alone(lowered: &lower::Lowered) -> bool {
    matches!(lowered.program.roots, Some(reachable::OwnedRoots::Entry(_)))
}

/// The placed reads of unset bindings that `value`, a lost value, rests on.
fn reads_under(
    func: &Func,
    doomed: &FxHashMap<ValueId, Doom>,
    placed: &FxHashSet<ValueId>,
    parts: &FxHashMap<ValueId, Vec<ValueId>>,
    value: ValueId,
) -> Vec<(ValueId, u32)> {
    let mut found = Vec::new();
    let mut seen = FxHashSet::default();
    let mut frontier = vec![value];
    while let Some(at) = frontier.pop() {
        if !seen.insert(at) {
            continue;
        }
        if let OpKind::GlobalGet(global) = func.value(at).kind
            && placed.contains(&at)
            && matches!(doomed.get(&at), Some(Doom::Reads(_)))
        {
            found.push((at, global));
        }
        frontier.extend(
            operands_of(&func.value(at).kind)
                .into_iter()
                .filter(|operand| doomed.contains_key(operand)),
        );
        frontier.extend(parts.get(&at).into_iter().flatten());
    }
    found
}

/// The lost stores and calls that were part of making each object of `func`
/// ([`completes`]).
fn parts(func: &Func, doomed: &FxHashMap<ValueId, Doom>) -> FxHashMap<ValueId, Vec<ValueId>> {
    let mut parts: FxHashMap<ValueId, Vec<ValueId>> = FxHashMap::default();
    for &value in func.blocks.iter().flat_map(|block| &block.ops) {
        if doomed.contains_key(&value)
            && let Some(made) = completes(func, value)
        {
            parts.entry(made).or_default().push(value);
        }
    }
    parts
}

/// `covered`, the lost values that go to a lost binding, and everything that
/// was part of making one of them: `const x = new T(t)` leaves `x` unset, and
/// what reads `x` says so.
fn spoken_for(
    func: &Func,
    doomed: &FxHashMap<ValueId, Doom>,
    parts: &FxHashMap<ValueId, Vec<ValueId>>,
    covered: &FxHashSet<ValueId>,
) -> FxHashSet<ValueId> {
    let mut spoken = covered.clone();
    let mut frontier: Vec<ValueId> = covered.iter().copied().collect();
    while let Some(at) = frontier.pop() {
        let made_of = parts.get(&at).into_iter().flatten().copied();
        let operands = operands_of(&func.value(at).kind);
        for next in made_of.chain(operands) {
            if doomed.contains_key(&next) && spoken.insert(next) {
                frontier.push(next);
            }
        }
    }
    spoken
}

fn placed(func: &Func) -> FxHashSet<ValueId> {
    func.blocks
        .iter()
        .flat_map(|block| block.ops.iter().copied())
        .collect()
}

/// The stops module evaluation takes for the effects in `doomed` that no lost
/// binding speaks for (`covered`), in the program's entry modules.
pub(super) fn stops(
    lowered: &lower::Lowered,
    func: &Func,
    doomed: &FxHashMap<ValueId, Doom>,
    covered: &FxHashSet<ValueId>,
) -> Stops {
    let mut stops = Stops::default();
    if !runs_alone(lowered) {
        return stops;
    }
    let placed = placed(func);
    let parts = parts(func, doomed);
    let covered = spoken_for(func, doomed, &parts, covered);
    let mut named = FxHashSet::default();
    // Calls first: a store of a call's result is the call's statement.
    for calls in [true, false] {
        for &value in func.blocks.iter().flat_map(|block| &block.ops) {
            let op = func.value(value);
            if !doomed.contains_key(&value)
                || covered.contains(&value)
                || matches!(op.kind, OpKind::Call { .. }) != calls
                || !dce::has_effects(op)
                || !lowered.entry_sources.contains(&op.origin.location.file)
            {
                continue;
            }
            let reads = reads_under(func, doomed, &placed, &parts, value);
            if reads.is_empty() {
                continue;
            }
            let fresh = reads.iter().filter(|(read, _)| named.insert(*read)).count();
            if !calls && fresh == reads.len() {
                stops.stores.push((value, reads[0].1));
            }
            stops.effects.insert(value);
            stops.reads.extend(reads);
        }
    }
    stops.reads.sort_unstable_by_key(|(read, _)| read.0);
    stops.reads.dedup();
    stops
}

/// The reads that decide control flow through `value`, where evaluation can
/// stop at them: it has no answer for the condition, and nothing after the
/// statement is known to be right.
pub(super) fn deciding(
    lowered: &lower::Lowered,
    func: &Func,
    doomed: &FxHashMap<ValueId, Doom>,
    value: ValueId,
) -> Vec<(ValueId, u32)> {
    if !runs_alone(lowered)
        || !lowered
            .entry_sources
            .contains(&func.value(value).origin.location.file)
    {
        return Vec::new();
    }
    reads_under(func, doomed, &placed(func), &parts(func, doomed), value)
}

/// What the program says when it stops at a read of `global`.
pub(super) fn message(lowered: &lower::Lowered, global: u32) -> String {
    let name = lowered
        .program
        .globals
        .get(global as usize)
        .map_or_else(|| global.to_string(), |global| global.name.clone());
    match lowered.stale_globals.get(&global) {
        Some(stale) => format!(
            "reading `{name}`, which a statement that was refused would have assigned: {}",
            stale.reason
        ),
        None => format!("reading `{name}`, whose initializer was not compiled"),
    }
}

/// Put a stop where `read` stands. What follows it in the block stays until
/// [`end_at_stops`]: its assignments still count as made, for no reader of one
/// runs after a stop.
pub(super) fn stop_before(func: &mut Func, read: ValueId, message: String) {
    let origin = func.value(read).origin.clone();
    let Some((block, at)) = func.blocks.iter().enumerate().find_map(|(index, block)| {
        let at = block.ops.iter().position(|value| *value == read)?;
        Some((index, at))
    }) else {
        return;
    };
    let stop = refused::stop(func, message, &origin);
    func.blocks[block].ops.splice(at..at, stop.ops);
}

/// As [`stop_before`], ending the block there: what follows needs the answer.
/// Whether `read` was still placed: an earlier stop may have ended its block.
pub(super) fn stop_at(func: &mut Func, read: ValueId, message: String) -> bool {
    let place = func.blocks.iter().enumerate().find_map(|(index, block)| {
        let at = block.ops.iter().position(|value| *value == read)?;
        Some((index, at))
    });
    if let Some((block, at)) = place {
        refused::stop_at_call(func, block, at, message);
    }
    place.is_some()
}

/// End module evaluation at each stop, once nothing asks any more what it
/// assigns.
pub(super) fn end_at_stops(lowered: &mut lower::Lowered) {
    let mut ended = false;
    for func in &mut lowered.program.funcs {
        if !lower::evaluates_module_scope(&func.name) {
            continue;
        }
        for index in 0..func.blocks.len() {
            let stop = func.blocks[index].ops.iter().position(|value| {
                matches!(&func.value(*value).kind, OpKind::Call { callee: Callee::External(name), .. }
                    if name == "nts_refused")
            });
            let block = &mut func.blocks[index];
            if let Some(at) = stop
                && (at + 1 < block.ops.len() || block.terminator != Terminator::Unreachable)
            {
                block.ops.truncate(at + 1);
                block.terminator = Terminator::Unreachable;
                ended = true;
            }
        }
    }
    if ended {
        dce::prune_unreachable_blocks(&mut lowered.program);
    }
}
