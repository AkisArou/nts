//! One holder for every generator that is stepped directly.
//!
//! An async generator whose class has no request queue is stepped by whoever
//! walks it, and nothing in the frame would notice a second walk: the program
//! would answer wrongly or stop with nothing said. `lower::queued_generators`
//! decides which classes that is safe for, from the source, before any body is
//! lowered. This reads the lowered program and refuses, by name, a function
//! where that decision does not hold.
//!
//! The two see different things. The source says `T`, `unknown` or an
//! interface where a generator is held as one, and the decision has to know
//! each way that can happen. Here every generic is a copy at its own types, so
//! a generator is its class wherever it is held, and holding it is a store.
//!
//! One crossing is not a holder. A call through a function type may enter the
//! closure by its erased entry, whose answer is erased only to be returned, and
//! the caller reads it straight back. So an entry may do that, and every call
//! of a signature such an entry answers has to be one that reads the answer
//! back once and does nothing else with it.

use rustc_hash::{FxHashMap, FxHashSet};

use super::{
    Callee, Func, GeneratorKind, HirType, ManagedType, OpKind, Program, Terminator, TypeId,
    Uncompiled, ValueId, suspend,
};
use nts_diagnostics::Diagnostic;

/// What a closure's erased entry is named by, after its class.
pub(super) const ERASED_ENTRY: &str = "#erased_call";

const REASON: &str = "an async generator with a second holder, in a program that steps it as \
                      though it had one";

/// The classes and frames stepped directly, and what steps them.
struct Direct {
    types: FxHashSet<TypeId>,
    steps: FxHashSet<String>,
    /// The signatures an erased entry answers one of these through.
    answered: FxHashSet<TypeId>,
}

/// How often each value of a function is read, and the operation that did last.
struct Reads(Vec<(u32, Option<ValueId>)>);

impl Reads {
    fn of(func: &Func) -> Self {
        let mut reads = vec![(0, None); func.values.len()];
        for block in &func.blocks {
            for &op in &block.ops {
                for value in super::operands_of(&func.value(op).kind) {
                    let read = &mut reads[value.0 as usize];
                    *read = (read.0 + 1, Some(op));
                }
            }
            for value in super::operands_of_terminator(&block.terminator) {
                let read = &mut reads[value.0 as usize];
                *read = (read.0 + 1, None);
            }
        }
        Self(reads)
    }

    fn once(&self, value: ValueId) -> bool {
        self.0[value.0 as usize].0 == 1
    }

    fn never(&self, value: ValueId) -> bool {
        self.0[value.0 as usize].0 == 0
    }

    /// The one operation that reads a value.
    fn reader(&self, value: ValueId) -> Option<ValueId> {
        self.0[value.0 as usize].1.filter(|_| self.once(value))
    }
}

/// What happens to a generator at one place.
#[derive(Clone, Copy, PartialEq, Eq)]
enum What {
    Stepped,
    /// Another holder has it from here on.
    Moved,
    /// The value is a new one from here on.
    Made,
}

#[derive(Clone, Copy)]
struct Event {
    block: usize,
    what: What,
    value: ValueId,
}

/// What an operation does with a generator it is given.
enum Done {
    /// Asks something of the frame, and keeps nothing.
    Looked,
    Stepped,
    /// Hands it to a function, which holds it as its class.
    Moved,
    /// Anything else: a store, an erasure, a callee that sees another type.
    Kept,
}

/// Refuse every function that gives a directly stepped generator a second
/// holder. Answers whether it refused any.
pub(super) fn refuse_shared(program: &mut Program, diagnostics: &mut Vec<Diagnostic>) -> bool {
    let Some(direct) = Direct::of(program) else {
        return false;
    };
    let callees = Callees::of(program);
    let shared: Vec<(String, ValueId)> = program
        .funcs
        .iter()
        .filter_map(|func| Some((func.name.clone(), direct.shared_in(func, &callees)?)))
        .collect();
    for (name, value) in &shared {
        if let Some(func) = program.funcs.iter().find(|func| func.name == *name) {
            diagnostics.push(Diagnostic::error(
                "NTS1001",
                REASON,
                func.value(*value).origin.location,
            ));
        }
        program
            .uncompiled
            .push(Uncompiled::refused(name.clone(), REASON.to_owned()));
    }
    program
        .funcs
        .retain(|func| !shared.iter().any(|(name, _)| *name == func.name));
    !shared.is_empty()
}

impl Direct {
    /// `None` where the program has none, which is most of them.
    fn of(program: &Program) -> Option<Self> {
        let mut direct = Self {
            types: FxHashSet::default(),
            steps: FxHashSet::default(),
            answered: FxHashSet::default(),
        };
        for func in &program.funcs {
            if let Some(frame) = &func.frame
                && frame.kind == GeneratorKind::Async
                && !frame.queued
            {
                direct.types.extend([frame.ty, frame.declared]);
                direct.steps.extend(suspend::provides(func));
            }
        }
        if direct.types.is_empty() {
            return None;
        }
        for layout in &program.layouts {
            if layout.types.iter().any(|ty| direct.types.contains(ty)) {
                direct.types.extend(&layout.types);
                direct.steps.extend(layout.methods.values().cloned());
            }
        }
        for func in &program.funcs {
            if is_an_erased_entry(func)
                && func.values.iter().any(|op| {
                    matches!(op.kind, OpKind::Erase { value, .. } if direct.holds(func, value))
                })
                && let Some(HirType::Managed(ManagedType::Object(closure))) =
                    func.params.first().map(|param| &param.ty)
            {
                direct.answer_through(program, *closure);
            }
        }
        Some(direct)
    }

    /// Every signature a closure class can be called as.
    fn answer_through(&mut self, program: &Program, closure: TypeId) {
        let mut at = program
            .layouts
            .iter()
            .find(|layout| layout.types.contains(&closure));
        while let Some(layout) = at {
            if layout.types.iter().all(|ty| !self.answered.insert(*ty)) {
                return;
            }
            at = program
                .base_layout(layout)
                .map(|base| &program.layouts[base]);
        }
    }

    fn holds(&self, func: &Func, value: ValueId) -> bool {
        self.is_one(&func.value(value).ty)
    }

    fn is_one(&self, ty: &HirType) -> bool {
        matches!(ty, HirType::Managed(ManagedType::Object(ty)) if self.types.contains(ty))
    }

    /// A value of `func` that gives a generator a second holder, if any does.
    fn shared_in(&self, func: &Func, callees: &Callees<'_>) -> Option<ValueId> {
        if !(0..func.values.len())
            .map(value_at)
            .any(|value| self.holds(func, value) || self.answers_erased(func, value))
        {
            return None;
        }
        let reads = Reads::of(func);
        let mut same: Vec<usize> = (0..func.values.len()).collect();
        let mut events: Vec<Event> = Vec::new();
        for (block, body) in func.blocks.iter().enumerate() {
            for &op in &body.ops {
                let event = |what, value| Event { block, what, value };
                let kind = &func.value(op).kind;
                let mut made = None;
                if gives_away(kind, &self.answered, func) {
                    return Some(op);
                }
                if self.answers_erased(func, op) && !self.read_back(func, op, &reads) {
                    return Some(op);
                }
                if self.holds(func, op) {
                    if !self.is_new(func, kind, &reads) {
                        return Some(op);
                    }
                    made = Some(event(What::Made, op));
                }
                for value in super::operands_of(kind) {
                    if !self.holds(func, value) {
                        continue;
                    }
                    match self.done_by(func, kind, value, callees) {
                        // Erased to be returned, which `answered` follows.
                        Done::Kept
                            if is_an_erased_entry(func)
                                && matches!(kind, OpKind::Erase { .. })
                                && reads.once(op)
                                && matches!(body.terminator, Terminator::Return(Some(answer)) if answer == op) =>
                        {
                            events.push(event(What::Moved, value));
                        }
                        Done::Kept => return Some(op),
                        Done::Moved => events.push(event(What::Moved, value)),
                        Done::Stepped => events.push(event(What::Stepped, value)),
                        Done::Looked => {}
                    }
                }
                events.extend(made);
            }
            if let Terminator::Return(Some(value)) = body.terminator
                && self.holds(func, value)
            {
                if !self.is_one(&func.return_type) {
                    return Some(value);
                }
                events.push(Event {
                    block,
                    what: What::Moved,
                    value,
                });
            }
            for (target, args) in edges(&body.terminator) {
                for (&given, &taken) in args.iter().zip(&func.blocks[target].params) {
                    match (self.holds(func, given), self.holds(func, taken)) {
                        (true, true) => join(&mut same, given, taken),
                        (false, false) => {}
                        _ => return Some(given),
                    }
                }
            }
        }
        let mut generators: FxHashMap<usize, (Vec<ValueId>, Vec<Event>)> = FxHashMap::default();
        for value in (0..func.values.len()).map(value_at) {
            if self.holds(func, value) {
                let (names, _) = generators.entry(root(&mut same, value)).or_default();
                names.push(value);
            }
        }
        for event in events {
            if let Some((_, events)) = generators.get_mut(&root(&mut same, event.value)) {
                events.push(event);
            }
        }
        generators
            .values()
            .filter_map(|(names, events)| used_again(func, names, events))
            .min()
    }

    /// Whether a value is one nothing else goes on holding: made here, given to
    /// this function, or read once out of an answer or an entry's parameter.
    fn is_new(&self, func: &Func, kind: &OpKind, reads: &Reads) -> bool {
        match kind {
            OpKind::Param(_)
            | OpKind::BlockParam(_)
            | OpKind::Call { .. }
            | OpKind::OwnFrame
            | OpKind::ConstNull => true,
            OpKind::Unerase { value, .. } => {
                reads.once(*value)
                    && (self.answers_erased(func, *value)
                        || is_an_erased_entry(func)
                            && matches!(func.value(*value).kind, OpKind::Param(_)))
            }
            _ => false,
        }
    }

    /// Whether a value is the erased answer of a call that may be answered with
    /// a generator.
    fn answers_erased(&self, func: &Func, value: ValueId) -> bool {
        let op = func.value(value);
        let OpKind::Call {
            callee: Callee::Closure { .. },
            args,
            ..
        } = &op.kind
        else {
            return false;
        };
        op.ty == HirType::Erased
            && args.first().is_some_and(|callee| {
                matches!(
                    &func.value(*callee).ty,
                    HirType::Managed(ManagedType::Object(ty)) if self.answered.contains(ty)
                )
            })
    }

    /// Whether an erased answer is dropped, or becomes a generator again by its
    /// one reader.
    fn read_back(&self, func: &Func, answer: ValueId, reads: &Reads) -> bool {
        reads.never(answer)
            || reads.reader(answer).is_some_and(|reader| {
                self.holds(func, reader)
                    && matches!(func.value(reader).kind, OpKind::Unerase { .. })
            })
    }

    fn done_by(&self, func: &Func, kind: &OpKind, value: ValueId, callees: &Callees<'_>) -> Done {
        match kind {
            OpKind::Retain(_)
            | OpKind::Release(_)
            | OpKind::FieldGet { .. }
            | OpKind::InstanceOf { .. }
            | OpKind::Binary { .. } => Done::Looked,
            OpKind::FieldSet { value: stored, .. } if *stored != value => Done::Looked,
            OpKind::Call { callee, args, .. } => {
                let mut taken = (0..args.len()).filter(|at| args[*at] == value);
                let (Some(at), None) = (taken.next(), taken.next()) else {
                    return Done::Kept;
                };
                match callee {
                    Callee::Direct(name) | Callee::Virtual { declared: name, .. }
                        if self.steps.contains(name) =>
                    {
                        Done::Stepped
                    }
                    Callee::Direct(name) if self.takes(callees.named(name), at) => Done::Moved,
                    Callee::Virtual { slot, declared }
                        if self.takes(callees.named(declared), at)
                            && callees
                                .answering(*slot, &func.value(args[0]).ty)
                                .all(|other| self.takes(Some(other), at)) =>
                    {
                        Done::Moved
                    }
                    // A typed call, which is one only where every closure that
                    // can answer it takes exactly these (`typed_signatures`).
                    Callee::Closure { .. } => Done::Moved,
                    _ => Done::Kept,
                }
            }
            _ => Done::Kept,
        }
    }

    /// Whether a function's parameter is a generator's class. One that is not
    /// here was refused, and its callers go with it.
    fn takes(&self, callee: Option<&Func>, at: usize) -> bool {
        callee
            .and_then(|callee| callee.params.get(at))
            .is_none_or(|param| self.is_one(&param.ty))
    }
}

/// The functions a call can reach.
struct Callees<'a> {
    program: &'a Program,
    by_name: FxHashMap<&'a str, &'a Func>,
    /// The layouts with a method in each dispatch slot.
    by_slot: FxHashMap<u32, Vec<usize>>,
}

impl<'a> Callees<'a> {
    fn of(program: &'a Program) -> Self {
        let mut by_slot: FxHashMap<u32, Vec<usize>> = FxHashMap::default();
        for (at, layout) in program.layouts.iter().enumerate() {
            for slot in layout.methods.keys() {
                by_slot.entry(*slot).or_default().push(at);
            }
        }
        Self {
            program,
            by_name: program
                .funcs
                .iter()
                .map(|func| (func.name.as_str(), func))
                .collect(),
            by_slot,
        }
    }

    fn named(&self, name: &str) -> Option<&'a Func> {
        self.by_name.get(name).copied()
    }

    /// The methods a slot holds in the classes a receiver may be one of.
    fn answering(&self, slot: u32, receiver: &HirType) -> impl Iterator<Item = &'a Func> {
        let receiver = match receiver {
            HirType::Managed(ManagedType::Object(ty)) => Some(*ty),
            _ => None,
        };
        self.by_slot
            .get(&slot)
            .into_iter()
            .flatten()
            .filter(move |at| receiver.is_none_or(|receiver| self.is_a(**at, receiver)))
            .filter_map(move |at| self.program.layouts[*at].methods.get(&slot))
            .filter_map(|name| self.named(name))
    }

    fn is_a(&self, layout: usize, class: TypeId) -> bool {
        let layouts = &self.program.layouts;
        let mut at = Some(layout);
        for _ in 0..layouts.len() {
            let Some(layout) = at.map(|at| &layouts[at]) else {
                return false;
            };
            if layout.types.contains(&class) || layout.interfaces.contains(&class) {
                return true;
            }
            at = self.program.base_layout(layout);
        }
        false
    }
}

/// A closure's entry for a caller that knows only its function type.
fn is_an_erased_entry(func: &Func) -> bool {
    func.name
        .strip_suffix(super::lower::RAISING_SUFFIX)
        .unwrap_or(&func.name)
        .ends_with(ERASED_ENTRY)
}

/// Whether an operation gives a function that may answer a generator to code
/// outside the program, which reads its answer as it likes.
fn gives_away(kind: &OpKind, answered: &FxHashSet<TypeId>, func: &Func) -> bool {
    matches!(
        kind,
        OpKind::Call { callee: Callee::External(_) | Callee::Native(_), args, .. }
            if args.iter().any(|given| matches!(
                &func.value(*given).ty,
                HirType::Managed(ManagedType::Object(ty)) if answered.contains(ty)
            ))
    )
}

/// The generator of these events, where it is used after it was handed on.
///
/// `names` are the values that edges pass to one another, so any of them may be
/// the one handed on, except that two made here are two generators. Each is
/// followed by itself from there: it is another generator once it is made again,
/// or once an edge gives it one. A block is entered once by each.
fn used_again(func: &Func, names: &[ValueId], events: &[Event]) -> Option<ValueId> {
    let mut in_block: FxHashMap<usize, Vec<&Event>> = FxHashMap::default();
    let mut made: FxHashSet<ValueId> = FxHashSet::default();
    for event in events {
        in_block.entry(event.block).or_default().push(event);
        if event.what == What::Made {
            made.insert(event.value);
        }
    }
    let mut from: Vec<(usize, usize, ValueId)> = Vec::new();
    for (&block, here) in &in_block {
        for (at, event) in here.iter().enumerate() {
            if event.what == What::Moved {
                from.extend(
                    names
                        .iter()
                        .filter(|name| {
                            **name == event.value
                                || !(made.contains(name) && made.contains(&event.value))
                        })
                        .map(|name| (block, at + 1, *name)),
                );
            }
        }
    }
    let mut entered: FxHashSet<(usize, ValueId)> = FxHashSet::default();
    while let Some((block, at, name)) = from.pop() {
        let next = in_block
            .get(&block)
            .and_then(|here| here[at..].iter().find(|event| event.value == name));
        match next {
            Some(event) if event.what == What::Made => continue,
            Some(event) => return Some(event.value),
            None => {}
        }
        for (target, args) in edges(&func.blocks[block].terminator) {
            let params = &func.blocks[target].params;
            let given = args
                .iter()
                .zip(params)
                .filter_map(|(given, taken)| (*given == name).then_some(*taken));
            for name in given.chain((!params.contains(&name)).then_some(name)) {
                if entered.insert((target, name)) {
                    from.push((target, 0, name));
                }
            }
        }
    }
    None
}

fn edges(terminator: &Terminator) -> Vec<(usize, &[ValueId])> {
    match terminator {
        Terminator::Jump { target, args } => vec![(target.0 as usize, args)],
        Terminator::Branch {
            then_target,
            then_args,
            else_target,
            else_args,
            ..
        } => vec![
            (then_target.0 as usize, then_args),
            (else_target.0 as usize, else_args),
        ],
        Terminator::Return(_) | Terminator::Unreachable | Terminator::FellThrough => Vec::new(),
    }
}

fn value_at(at: usize) -> ValueId {
    ValueId(u32::try_from(at).unwrap_or(u32::MAX))
}

fn root(same: &mut [usize], value: ValueId) -> usize {
    let mut at = value.0 as usize;
    while same[at] != at {
        same[at] = same[same[at]];
        at = same[at];
    }
    at
}

fn join(same: &mut [usize], one: ValueId, other: ValueId) {
    let (one, other) = (root(same, one), root(same, other));
    same[one] = other;
}

#[cfg(test)]
mod tests;
