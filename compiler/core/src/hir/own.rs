//! Who owns what, and for how long.
//!
//! # One answer per value
//!
//! Every managed value in a function gets exactly one [`Ownership`], and every
//! decision about counting reads it. That is why this module exists, and it is
//! worth saying why, because the arrangement it replaced was not obviously
//! wrong.
//!
//! There were four predicates. `borrows_safely` asked of a load whether it
//! needed a retain; `slot_ownership` asked of a value whether it was borrowed
//! everywhere it was live; `survives_the_function` asked of a container whether
//! it outlived the frame; and [`super::escape`] asked the same of an
//! allocation. Each was locally right. Each was consulted at a different site.
//!
//! Three of them are gone. What is left of the first two are private steps of
//! [`analyze`] -- `slot_ownership` for the whole-function answer and
//! `borrows_safely` for the block-local one -- and nothing outside this module
//! can consult either. The third was two lines wrapping `anchored` and
//! `slot_survives`, and is inlined. The fourth, `escape`, is a separate pass
//! and is left alone rather than copied.
//!
//! `mutating` survives as one column of [`Summaries`] rather than as a
//! free-standing predicate. Record 0024 argues it should become per-slot, and
//! it should; what it does not yet have is a number to move. Every case in
//! `tooling/memory` is at its floor with the boolean, and the benchmark rows
//! that are still slow are slow from allocation.
//!
//! Three times that cost a use-after-free or a leak, and every one was two
//! halves of a single convention changed apart: a store that moved a borrow, an
//! edge that stopped retaining while a store went on moving, a callee that
//! stopped retaining while a caller went on releasing. A set of predicates
//! cannot be inconsistent with itself in only one place -- somebody has to ask
//! all of them the same question. Now it is asked once.
//!
//! # What decides it
//!
//! An *anchor* is a place alive for a reason nothing here can affect: a
//! parameter, because the caller holds it for the length of the call; a local
//! the frame owns, whose live range this stretches to every exit; or a slot of
//! something already anchored. A value borrowed from an anchor needs no count
//! of its own, and the whole of this module is working out which those are.
//!
//! Two fixpoints run in opposite directions, which is not an accident.
//! Borrowing is a *safety* property -- nothing on any path kills the anchor --
//! so it is a greatest fixpoint, assumed and then contradicted. Freshness is a
//! *must* property and is one too. The obligation to release accumulates and is
//! a least one. Borrowing and releasing shared a direction once, and the
//! traversal every real program is made of eliminated nothing.

use super::contents::slots::{self, Fresh, freshness, slot_of};
use super::liveness;
use super::memory::outcomes::{self, DirectEffects, Exit};
use super::{BlockId, Func, HirType, Layout, ManagedType, OpKind, Program, ValueId};

pub(super) mod entries;
pub(super) mod moved_slots;
pub(super) mod taken_slots;
pub use entries::{EntryDecision, EntryDecisionKind, source_name};

/// What one value holds.
///
/// Exactly one of these per value. The counting pass does no reasoning of its
/// own: it reads this and emits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ownership {
    /// No count to change: a constant, a frame object, anything immortal, or a
    /// value whose type cannot hold a reference at all.
    Unowned,
    /// Arrives already holding a reference -- an allocation, a call, a
    /// concatenation, or a block parameter the edge retained for.
    Produced,
    /// Must take a reference of its own, here.
    Copied,
    /// Holds one taken *out of* a slot, because the slot is overwritten before
    /// anything else can reach it. No retain here, and the store that
    /// overwrites gives nothing back.
    Taken,
    /// Holds none. Something else keeps it alive for as long as it is used.
    Borrowed,
}

/// What each function in the program does to what it is given.
///
/// The per-function summary record 0024 asks for. It named four columns; three
/// are here, and the fourth -- `escapes` -- already lives in [`super::escape`]
/// and is not written twice.
#[derive(Debug)]
pub struct Summaries {
    /// Functions that write through something, anywhere they can reach.
    mutates: rustc_hash::FxHashSet<String>,
    /// Dispatch slots some implementation of which does. See [`mutating_slots`].
    mutating_slots: rustc_hash::FxHashSet<u32>,
    /// Functions that leave an object exactly as fresh as it arrived.
    harmless: rustc_hash::FxHashSet<String>,
    /// Functions whose result is one of their own parameters.
    hands_back: rustc_hash::FxHashSet<String>,
    /// Functions returning a handle the stack keeps alive
    /// (`native::Family::stack_rooted`) to compiled callers only. See
    /// [`returning_from_the_stack`].
    stack_returns: rustc_hash::FxHashSet<String>,
    /// Parameter slots each function takes ownership of, by function name.
    consumes: ReferenceConsumption,
    /// `(what, into)` parameter slots each function stores, by function name.
    /// See [`Summaries::stores_of`].
    stores: super::liveness::StoreRelations,
    /// Shared point-sensitive slot facts and their interprocedural contracts.
    slots: slots::Summaries,
    /// Globals holding a zero before anything runs, by index.
    ///
    /// Which is every reference-typed global: `Global::initial` is what it
    /// holds before the program starts, and a pointer's zero is a null. The
    /// module initializer is the one function that can use it -- see
    /// [`initializing_stores`] -- because it is the one function that runs
    /// before anything has had a chance to write one.
    starts_zero: rustc_hash::FxHashSet<u32>,
    /// Globals no write can take a value away from, by index: declared `const`
    /// and written at most once in the whole program, after every pass that can
    /// add a write. See [`settled_globals`].
    settled_globals: rustc_hash::FxHashSet<u32>,
    /// Whether any value in the program is a counted foreign handle, whose
    /// release can run foreign code that reaches back into the program. See
    /// [`holds_foreign_counts`].
    foreign_counts: bool,
    /// The product's contract at an uncaught throw.
    pub(super) exit: Exit,
    /// What each operation may load and store, for a take
    /// ([`super::slot_effects`]).
    effects: super::slot_effects::SlotEffects,
}

impl Summaries {
    pub(in crate::hir) fn slot_contracts(
        &self,
    ) -> (&rustc_hash::FxHashSet<String>, &slots::Summaries) {
        (&self.harmless, &self.slots)
    }

    /// Whether a function hands back one of its parameters, and so owes nothing
    /// on the way out: the caller is holding it already.
    #[must_use]
    pub fn hands_back(&self, name: &str) -> bool {
        self.hands_back.contains(name)
    }

    /// Which parameter slots a function takes ownership of. See [`consuming`].
    #[must_use]
    pub fn consumes(&self, name: &str) -> Option<&rustc_hash::FxHashSet<u32>> {
        self.consumes.get(name)
    }

    /// What a call's callee stores of its arguments into the others, for
    /// liveness to name a frame object by the argument it went into
    /// (`liveness::analyze_with`). Known for a direct call; `None` for a
    /// dispatch, whose bodies need not agree.
    #[must_use]
    pub fn stores_of(&self, callee: &super::Callee) -> Option<&[(u32, u32)]> {
        self.stores.get(callee)
    }

    /// Whether a function returns a stack-rooted handle with no count: its
    /// result is on its caller's stack the moment it returns, and only
    /// compiled code calls it. See [`returning_from_the_stack`].
    #[must_use]
    pub fn returns_from_the_stack(&self, name: &str) -> bool {
        self.stack_returns.contains(name)
    }
}

/// Functions that hand back a stack-rooted handle (`native::Family::
/// stack_rooted`) and owe their caller no count for it.
///
/// A count on a returned value is what lets a caller keep it, and for a
/// handle the host finds on the stack the caller's own frame does that: the
/// value goes from the callee's return register into the caller's, and the
/// caller counts it only where it leaves the stack, as it would a foreign
/// +0 result. So `element(c, "tr")` returning the node it made costs no
/// root, and neither does the caller's every exit releasing one.
///
/// Only where every caller is compiled code calling it by name: an export
/// returns to C, which may keep the handle anywhere; a method or closure body
/// is reached through a table whose caller cannot see which body ran, and a
/// suspension's resume is called by the runtime. Those keep the owned
/// convention -- `lent`, the set `hands_back` and `consumes` already exclude.
fn returning_from_the_stack(
    program: &Program,
    lent: &rustc_hash::FxHashSet<&str>,
) -> rustc_hash::FxHashSet<String> {
    let resumed: rustc_hash::FxHashSet<&str> = program
        .funcs
        .iter()
        .flat_map(|func| func.values.iter())
        .filter_map(|op| match &op.kind {
            OpKind::Suspend { resume, .. } => Some(resume.as_str()),
            _ => None,
        })
        .collect();
    let outside = super::reachable::outside_callers(program);
    program
        .funcs
        .iter()
        .filter(|func| {
            !outside.contains(func.name.as_str())
                && !lent.contains(func.name.as_str())
                && !resumed.contains(func.name.as_str())
                && func
                    .return_type
                    .counted_family()
                    .is_some_and(super::native::Family::stack_rooted)
        })
        .map(|func| func.name.clone())
        .collect()
}

/// The globals a load of which is a borrow for a whole function: declared
/// `const`, and written once, by module evaluation, at most once a run.
///
/// A borrow can dangle only if a write releases the value it borrows. Such a
/// global's one write -- the module initializer's store -- replaces the null it
/// held before anything ran, and releasing a null frees nothing. A load before
/// that store, in the initializer or a function it calls, reads the null, which
/// is what the language's temporal dead zone forbids anyway. So no load of it
/// outlives what it loaded: the global analogue of a settled field
/// ([`field_is_settled`]).
///
/// What that needs is a write that *runs* once, not one that is spelled once,
/// so a write counts twice where it could run twice: outside module
/// evaluation (`lower::evaluates_module_scope`, which runs once, a lazy
/// module's included), or inside a loop there. Counted over the program as it
/// is when ownership runs, after every pass that can add a write, so a second
/// writer anywhere -- the program's own or one a pass made -- leaves it out.
pub(super) fn settled_globals(program: &Program) -> rustc_hash::FxHashSet<u32> {
    let mut writes: rustc_hash::FxHashMap<u32, usize> = rustc_hash::FxHashMap::default();
    for func in &program.funcs {
        let evaluates = super::lower::evaluates_module_scope(&func.name);
        for (at, block) in func.blocks.iter().enumerate() {
            let mut repeats = None;
            for op in &block.ops {
                if let OpKind::GlobalSet { global, .. } = func.values[op.0 as usize].kind {
                    let once = evaluates
                        && !*repeats.get_or_insert_with(|| {
                            let here = BlockId(u32::try_from(at).unwrap_or(u32::MAX));
                            super::loops::in_a_cycle(func, here)
                        });
                    *writes.entry(global).or_default() += if once { 1 } else { 2 };
                }
            }
        }
    }
    program
        .globals
        .iter()
        .enumerate()
        .filter(|(_, global)| global.constant)
        .filter_map(|(at, _)| u32::try_from(at).ok())
        .filter(|at| writes.get(at).copied().unwrap_or(0) <= 1)
        .collect()
}

/// Whether any function names a counted foreign handle: an Objective-C,
/// `GObject`, COM or host object, which the program counts with its own
/// system's pair.
///
/// Every such handle enters as a value of its type -- a native call's result,
/// a parameter, a load -- so a program none of whose values has one holds
/// none, erased or not, and no release in it can run foreign code. That is
/// what lets a table write end no borrow ([`HelperEffect::of`]): giving up a
/// managed value frees memory and gives up its fields, and runs nothing.
pub(super) fn holds_foreign_counts(program: &Program) -> bool {
    program.funcs.iter().any(|func| {
        func.values.iter().any(|op| {
            // Erasure lowering can materialize a native handle from an
            // optional payload after the program capability is computed.
            let mut ty = &op.ty;
            while let HirType::PossiblyUndefined(payload) = ty {
                ty = payload;
            }
            ty.counting().is_some()
        })
    })
}

/// What a runtime helper can end of a borrow held across it.
///
/// One answer, read by both borrow decisions: the window of a borrow that
/// crosses blocks ([`Effects::of`]) and the block-local one
/// ([`Ends::of`]). Two readers deriving it apart is how a borrow is ended in
/// one and survives in the other.
#[derive(Clone, Copy, PartialEq, Eq)]
enum HelperEffect {
    /// Nothing: it overwrites no storage a borrow depends on and runs no
    /// program code (`runtime::stores_nothing`, including leaf-string cleanup).
    /// Without foreign handles, keyed lookups and table writers preserve
    /// borrows too. Key facts and reference counts do not overwrite slots, and
    /// table reads do not lend table storage.
    Nothing,
    /// An element borrow: it writes element storage and releases elements,
    /// but no field, and runs no program code (`keeps_field_borrows`).
    Elements,
    /// Every borrow: it may store anywhere or run program code.
    Every,
}

impl HelperEffect {
    fn of(kind: &OpKind, name: &str, exit: Exit, foreign_counts: bool) -> Self {
        if exit.terminates(kind)
            || super::runtime::leaves_slots_untouched(name, foreign_counts)
            || (!foreign_counts && super::runtime::writes_only_its_table(name))
        {
            Self::Nothing
        } else if super::keeps_field_borrows(name) {
            Self::Elements
        } else {
            Self::Every
        }
    }
}

/// Read every function once, before any of them is counted.
#[must_use]
pub fn summarize(program: &Program, layouts: &[Layout]) -> Summaries {
    summarize_with_foreign_counts(program, layouts, holds_foreign_counts(program))
}

pub(super) fn summarize_with_foreign_counts(
    program: &Program,
    layouts: &[Layout],
    foreign_counts: bool,
) -> Summaries {
    let exit = Exit::of(program);
    let releases = program.foreign_releases();
    let inputs: rustc_hash::FxHashMap<_, _> = program
        .funcs
        .iter()
        .map(|func| {
            (
                func.name.clone(),
                slots::Inputs::of(func, layouts, &program.globals, &releases),
            )
        })
        .collect();
    let harmless = initializing_only(program, layouts, &inputs);
    let lent = borrowed_entries(program);
    // Computed before the literal because the slot answer is derived from it:
    // a slot mutates when an implementation in it does.
    // One fixpoint for both: a slot reaches a store when an implementation in
    // it does, and a function reaches one when it calls such a slot. Computing
    // them in sequence would settle the first against a stale second.
    let (mutates, mutating_slots) = mutating(program, exit, foreign_counts);
    Summaries {
        exit,
        effects: super::slot_effects::SlotEffects::with(
            program,
            super::slot_effects::Around {
                exit,
                foreign_counts,
            },
        ),
        settled_globals: settled_globals(program),
        foreign_counts,
        starts_zero: program
            .globals
            .iter()
            .enumerate()
            .filter(|(_, global)| global.initial == 0.0 && global.ty.may_hold_a_reference())
            .filter_map(|(at, _)| u32::try_from(at).ok())
            .collect(),
        slots: slots::summarize(program, layouts, &harmless, inputs),
        mutating_slots,
        mutates,
        harmless,
        // **Not a function a dispatch table holds.** `hands_back` means "the caller
        // is holding this already, so I owe nothing on the way out", and a caller
        // that reached the function through a slot cannot know that: it sees one
        // `Callee::Virtual` and several possible bodies, of which some may hand a
        // parameter back and others return something fresh.
        //
        // **Measured.** `class Leaf extends Base { self() { return this } }` called
        // through `Base` emitted `v2 = methods[0](v1);` with **no retain**, while
        // the same call on a `Leaf`-typed receiver emitted
        // `v2 = Leaf__self(v1); nts_retain(v2);`. So every store through a virtual
        // `return this` stole a reference, and under `--rc` the React lane's GTK
        // driver lost its root Box and Button to it -- `GTK_IS_BUTTON failed`, then
        // abort. A release reaching zero while the object is buffered waits for the
        // next collection, which is why it surfaced only at a checkpoint.
        //
        // Excluding it makes `count_only_returns` retain at the return instead, so
        // the convention is uniformly "owned" and **both** call sites are right
        // without either knowing which body ran. That is the same repair `consumes`
        // makes for the parameter direction, with the same set.
        hands_back: hands_back_a_parameter(program, layouts)
            .into_iter()
            .filter(|name| !lent.contains(name.as_str()))
            .collect(),
        stack_returns: returning_from_the_stack(program, &lent),
        stores: super::liveness::StoreRelations::of(program),
        consumes: reference_consumption_with(program, layouts, &lent, exit),
    }
}

fn borrowed_entries(program: &Program) -> rustc_hash::FxHashSet<&str> {
    // **Every function some caller cannot see the target of.** Lifted out of
    // `consumes` below, where it was computed and explained, because a *second*
    // ownership fact needs the same set and the two must not derive it twice: a
    // function reached other than by a `Direct` call can neither take a parameter
    // over nor hand one back, for one reason -- the caller does not know which
    // body it is calling, so it cannot hold up its end of either convention.
    //
    // The comment inside `consumes` carries the argument and the case that forced
    // it (`Derived#keep(b, h) { h.box = b }` through a `Base`, which freed a live
    // `Box`). That case is the **parameter** half; `hands_back` is the **return**
    // half, and it was still wrong.
    super::reachable::borrowed_names(program)
        .into_iter()
        // A foreign caller holds its input through both return and a throw.
        // A wrapper cannot observe whether a consuming store ran before an
        // uncaught call jumped to its landing pad. Published entries therefore
        // use the same borrowed-input, owned-result convention as dispatch.
        // Keep the publication decision in the existing surface enumeration.
        // A region's clone counts nothing, so it takes nothing over: it is lent
        // its arguments, and its caller gives up its own (`regions`).
        .chain(
            program
                .funcs
                .iter()
                .map(|func| func.name.as_str())
                .filter(|name| super::regions::is_clone(name)),
        )
        .collect()
}

pub(super) type ReferenceConsumption = rustc_hash::FxHashMap<String, rustc_hash::FxHashSet<u32>>;

/// The handoffs inferred from the pristine body, before rewrites can hide a
/// parameter's consuming append.
pub(super) fn reference_consumption(program: &Program) -> ReferenceConsumption {
    reference_consumption_with(
        program,
        &program.layouts,
        &borrowed_entries(program),
        Exit::of(program),
    )
}

fn reference_consumption_with(
    program: &Program,
    layouts: &[Layout],
    lent: &rustc_hash::FxHashSet<&str>,
    exit: Exit,
) -> ReferenceConsumption {
    // A function takes over a parameter it stores only if every way
    // into it hands one over, and only a `Direct` call does
    // (`handing_over`). Two other ways in lend their arguments:
    //
    // - A foreign runtime -- an Objective-C method, a `GObject`
    //   virtual function, a COM override -- calls through an entry the
    //   backend emits, passing each argument borrowed, `self` at +0
    //   as ARC passes it (`ForeignClass::entered`).
    // - A dispatch: a method some table holds, reached by a
    //   `Callee::Virtual` whose target the caller cannot see, and a
    //   closure's body, reached through its table by a
    //   `Callee::Closure` or by a bridge C calls. A closure's body is
    //   in its layout's table like any method, which is why closures
    //   need no line of their own here.
    //
    // **The soundness of the second set is a fact about
    // `Layout::methods`**, not visible from its name: it lists the
    // slots something fills, and is empty where nothing overrides, so
    // a method no subclass overrides keeps the handover. A table
    // filled eagerly -- every class's methods, overridden or not --
    // would strip the handover everywhere, and nothing would go red,
    // since the cost is a retain rather than a free.
    //
    // Excluding a function adds a retain at its store, so a function
    // left out needlessly costs a count; one wrongly kept frees what
    // its store still points at. `Derived#keep(b, h) { h.box = b }`
    // through a `Base` did: the `Box` was freed and reused.
    let stored = program
        .funcs
        .iter()
        .filter(|func| !lent.contains(func.name.as_str()))
        .filter_map(|func| {
            let slots = consuming(func, layouts);
            (!slots.is_empty()).then(|| (func.name.clone(), slots))
        })
        .collect();
    let mut consumes = appended_parameters(program, layouts, lent, stored);
    if exit == Exit::Unknown || super::reachable::host_may_reenter_after_uncaught(program) {
        // Open entries and unknown products can skip the frame
        // before it stores an incoming reference. Keep the caller's
        // reference borrowed when a call can skip that handoff.
        // A function dropped here no longer takes over what its callers give
        // it, so a caller whose raising call was that give loses its excuse:
        // repeat until nothing more is dropped.
        let effects = DirectEffects::of(program);
        loop {
            let dropped: Vec<String> = program
                .funcs
                .iter()
                .filter(|func| {
                    consumes.contains_key(&func.name)
                        && raises_holding_a_given_parameter(func, &effects, &consumes)
                })
                .map(|func| func.name.clone())
                .collect();
            if dropped.is_empty() {
                break;
            }
            for name in dropped {
                consumes.remove(&name);
            }
        }
    }
    consumes
}

/// Whether an operation of `func` can raise past its frame while the frame
/// still holds a parameter it takes over, which the skipped rest of the body
/// would have given away or released.
///
/// [`can_raise_past_frame`] asks this of every operation. An operation is
/// excused when every parameter `func` takes over is already given away by
/// then, to a concatenation, a runtime helper or a callee that takes it over:
/// at the operation itself or before it in its block, or in a block that
/// dominates its block. `leaf(out, n) + "!"` gives `out` to `leaf` at the call
/// that may raise, and if it does, `leaf`'s own frame holds the string, not
/// this one; `tree#into` gives its caller's string to its first append, before
/// the recursive calls that may raise.
fn raises_holding_a_given_parameter(
    func: &Func,
    effects: &DirectEffects<'_>,
    consumes: &rustc_hash::FxHashMap<String, rustc_hash::FxHashSet<u32>>,
) -> bool {
    let parameters = func.parameter_values().unwrap_or_default();
    let taken: Vec<ValueId> = consumes
        .get(&func.name)
        .into_iter()
        .flatten()
        .filter_map(|slot| parameters.get(*slot as usize).copied().flatten())
        .collect();
    let giving: Vec<Vec<usize>> = func
        .blocks
        .iter()
        .map(|block| {
            taken
                .iter()
                .map(|parameter| {
                    block
                        .ops
                        .iter()
                        .position(|op| gives(&func.value(*op).kind, *parameter, consumes))
                        .unwrap_or(usize::MAX)
                })
                .collect()
        })
        .collect();
    let mut dominators: Option<Vec<Option<BlockId>>> = None;
    func.blocks.iter().enumerate().any(|(index, block)| {
        block.ops.iter().enumerate().any(|(at, id)| {
            let op = func.value(*id);
            let local_throw = matches!(block.terminator, super::Terminator::Unreachable)
                && outcomes::is_uncaught(&op.kind)
                && block.ops[at + 1..].iter().all(|tail| {
                    matches!(
                        func.value(*tail).kind,
                        OpKind::Retain(_) | OpKind::Release(_)
                    )
                });
            if local_throw || !effects.may_skip_handoff(op) {
                return false;
            }
            let idom = dominators.get_or_insert_with(|| {
                super::verify::dominators(func, &super::verify::reachable_blocks(func))
            });
            !(0..taken.len()).all(|parameter| {
                giving[index][parameter] <= at
                    || strict_dominators(idom, index)
                        .any(|above| giving[above][parameter] != usize::MAX)
            })
        })
    })
}

/// The blocks that strictly dominate block `index`, nearest first.
fn strict_dominators(idom: &[Option<BlockId>], index: usize) -> impl Iterator<Item = usize> + '_ {
    std::iter::successors(idom.get(index).copied().flatten(), |above| {
        idom.get(above.0 as usize)
            .copied()
            .flatten()
            .filter(|next| next != above)
    })
    .map(|block| block.0 as usize)
}

/// Whether `kind` gives `parameter` away: the left side of a concatenation, an
/// argument in a slot its runtime helper or callee takes over, or, in a body
/// counting has already placed, its release. A throw's cold region
/// (`cold_regions`) releases the string its function took over before the
/// throw, so the call into it hands the string over as the throw did in place.
fn gives(
    kind: &OpKind,
    parameter: ValueId,
    consumes: &rustc_hash::FxHashMap<String, rustc_hash::FxHashSet<u32>>,
) -> bool {
    match kind {
        OpKind::Release(released) => *released == parameter,
        OpKind::Binary {
            op: super::BinOp::Concat,
            lhs,
            rhs,
        } => *lhs == parameter && *rhs != parameter,
        OpKind::Call {
            callee: super::Callee::Direct(callee),
            args,
            ..
        } => {
            args.iter().filter(|arg| **arg == parameter).count() == 1
                && args
                    .iter()
                    .position(|arg| *arg == parameter)
                    .is_some_and(|at| {
                        u32::try_from(at).is_ok_and(|at| {
                            consumes
                                .get(callee)
                                .is_some_and(|slots| slots.contains(&at))
                        })
                    })
        }
        OpKind::Call {
            callee: super::Callee::External(helper),
            args,
            ..
        } => {
            args.iter().filter(|arg| **arg == parameter).count() == 1
                && self::consumes(helper).and_then(|slot| args.get(slot)) == Some(&parameter)
        }
        _ => false,
    }
}

fn can_raise_past_frame(func: &Func, effects: &DirectEffects<'_>) -> bool {
    func.blocks.iter().any(|block| {
        block.ops.iter().enumerate().any(|(at, id)| {
            let op = func.value(*id);
            // This throw leaves its own frame, whose incoming reference can be
            // released before the terminal transfer. Count operations may already
            // follow it when a diagnostic reader asks the summary after counting.
            let local_throw = matches!(block.terminator, super::Terminator::Unreachable)
                && outcomes::is_uncaught(&op.kind)
                && block.ops[at + 1..].iter().all(|tail| {
                    matches!(
                        func.value(*tail).kind,
                        OpKind::Retain(_) | OpKind::Release(_)
                    )
                });
            !local_throw && effects.may_skip_handoff(op)
        })
    })
}

/// One function's answer, for every value in it.
#[derive(Debug)]
pub struct Map {
    of: Vec<Ownership>,
    settled: rustc_hash::FxHashSet<ValueId>,
    /// How each settled store's slot is kept from a collection.
    closings: taken_slots::Closings,
    initializing: rustc_hash::FxHashSet<ValueId>,
    nulls: Vec<rustc_hash::FxHashSet<ValueId>>,
    inert: rustc_hash::FxHashSet<(ValueId, u32)>,
    /// Slots that are still a zero where each block ends. See
    /// [`initializing_stores`].
    still_zero: Vec<rustc_hash::FxHashSet<(ValueId, u32)>>,
    /// Parameters of *this* function that arrive owned, because every caller
    /// hands the reference over. See [`consuming`].
    owns: rustc_hash::FxHashSet<ValueId>,
    /// What each call takes ownership of, by the call's own value.
    hands_over: rustc_hash::FxHashMap<ValueId, Vec<ValueId>>,
}

impl Map {
    /// What this value holds.
    #[must_use]
    pub fn of(&self, value: ValueId) -> Ownership {
        self.of
            .get(value.0 as usize)
            .copied()
            .unwrap_or(Ownership::Unowned)
    }

    /// Whether this value needs no count of its own.
    #[must_use]
    pub fn borrowed(&self, value: ValueId) -> bool {
        self.of(value) == Ownership::Borrowed
    }

    /// Whether a store gives nothing back, because a [`Ownership::Taken`] load
    /// above it has already taken what the slot was holding.
    #[must_use]
    pub fn settles(&self, store: ValueId) -> bool {
        self.settled.contains(&store)
    }

    /// How the slots loads were taken out of are kept from a collection
    /// until their stores.
    #[must_use]
    pub(super) const fn closings(&self) -> &taken_slots::Closings {
        &self.closings
    }

    /// Whether a store writes over a zero, and so owes no load and no release
    /// -- and, because it adds an edge and removes none, cannot end anybody's
    /// borrow either.
    #[must_use]
    pub fn initializes(&self, store: ValueId) -> bool {
        self.initializing.contains(&store)
    }

    /// Whether a parameter of this function arrives owned, so storing it hands
    /// the reference on rather than needing one of its own.
    #[must_use]
    pub fn owns(&self, value: ValueId) -> bool {
        self.owns.contains(&value)
    }

    /// What a call takes ownership of: arguments the callee keeps, which the
    /// caller therefore moves or retains exactly as a store does.
    #[must_use]
    pub fn hands_over(&self, call: ValueId) -> &[ValueId] {
        self.hands_over.get(&call).map_or(&[], Vec::as_slice)
    }

    /// Whether a slot holds a zero where this block ends, so the walk over a
    /// frame object's fields can skip it there. A field cleared on the way out
    /// is the common shape: a cursor, a free list, a `next` set back to null.
    #[must_use]
    pub fn still_zero(&self, block: BlockId, object: ValueId, field: u32) -> bool {
        self.still_zero
            .get(block.0 as usize)
            .is_some_and(|zero| zero.contains(&(object, field)))
    }

    /// Whether a slot never holds anything that has to be given back, so the
    /// walk over a frame object's fields can skip it. See [`inert_slots`].
    #[must_use]
    pub fn inert(&self, object: ValueId, field: u32) -> bool {
        self.inert.contains(&(object, field))
    }

    /// Values proven null on entry to a block, where releasing is a call and a
    /// branch to decide nothing.
    #[must_use]
    pub fn null_in(&self, block: BlockId) -> Option<&rustc_hash::FxHashSet<ValueId>> {
        self.nulls.get(block.0 as usize)
    }
}

/// What each call in a function takes ownership of, by the call's own value.
///
/// A runtime helper says so in [`consumes`]; a function with a body says so by
/// storing the parameter on every path out, which is [`consuming`]. Either way
/// the caller owes the callee a reference, and hands over the one it is holding
/// where it can.
fn handing_over(
    func: &Func,
    summaries: &Summaries,
) -> rustc_hash::FxHashMap<ValueId, Vec<ValueId>> {
    let mut over: rustc_hash::FxHashMap<ValueId, Vec<ValueId>> = rustc_hash::FxHashMap::default();
    for block in &func.blocks {
        for value in &block.ops {
            let kind = &func.value(*value).kind;
            let OpKind::Call { callee, args, .. } = kind else {
                continue;
            };
            let taken: Vec<ValueId> = match callee {
                super::Callee::External(_) if summaries.exit.terminates(kind) => Vec::new(),
                super::Callee::External(name) => consumes(name)
                    .and_then(|slot| args.get(slot).copied())
                    .into_iter()
                    .collect(),
                super::Callee::Direct(name) => summaries
                    .consumes(name)
                    .map(|slots| {
                        let mut slots: Vec<u32> = slots.iter().copied().collect();
                        slots.sort_unstable();
                        slots
                            .into_iter()
                            .filter_map(|slot| args.get(slot as usize).copied())
                            .collect()
                    })
                    .unwrap_or_default(),
                // A foreign function says which of its parameters it takes over
                // (`init` consumes its receiver), and only for counted handles
                // does the count here have anything to hand.
                super::Callee::Native(target) => target
                    .consumes
                    .iter()
                    .filter_map(|slot| args.get(*slot).copied())
                    .filter(|arg| func.values[arg.0 as usize].ty.counting().is_some())
                    .collect(),
                // Which body a dispatch reaches is decided by a receiver this
                // cannot see, and they need not agree about what they keep.
                super::Callee::Virtual { .. } | super::Callee::Closure { .. } => Vec::new(),
            };
            // **Never a frame object.** A callee that keeps its argument keeps
            // a pointer, and retaining an immortal header is a no-op, so
            // handing the frame's reference over handed over nothing -- except
            // the duty its death carries, the walk giving back its fields,
            // which then no one ran. `new Holder(new Item(n))` with both in the
            // frame leaked the item's string once per call. The object dies
            // with the frame, and the frame keeps the walk; liveness keeps it
            // alive for as long as the callee's container names it.
            let taken: Vec<ValueId> = taken
                .into_iter()
                .filter(|arg| {
                    !matches!(
                        func.values[arg.0 as usize].kind,
                        OpKind::ObjectNew { frame: true, .. }
                    )
                })
                .collect();
            if !taken.is_empty() {
                over.insert(*value, taken);
            }
        }
    }
    over
}

/// What `analyze` has settled before it says what each value holds.
struct Decided<'a> {
    /// Borrowed for their whole life. See [`slot_ownership`].
    crossing: &'a rustc_hash::FxHashSet<ValueId>,
    /// Slots holding nothing that needs a count. See [`inert_slots`].
    inert: &'a rustc_hash::FxHashSet<(ValueId, u32)>,
    /// Loads that take the slot's reference. See [`taking`].
    takes: &'a rustc_hash::FxHashSet<ValueId>,
}

/// One [`Ownership`] per value, from what has already been settled.
fn classify(
    func: &Func,
    layouts: &[Layout],
    summaries: &Summaries,
    live: &liveness::Liveness,
    decided: &Decided<'_>,
    of: &mut [Ownership],
) {
    // What anything reads, for the one rule below that asks.
    let read: rustc_hash::FxHashSet<ValueId> = func
        .blocks
        .iter()
        .flat_map(|block| {
            block
                .ops
                .iter()
                .flat_map(|value| super::operands_of(&func.values[value.0 as usize].kind))
                .chain(super::operands_of_terminator(&block.terminator))
        })
        .collect();
    for (at, block) in func.blocks.iter().enumerate() {
        let here = BlockId(u32::try_from(at).unwrap_or(u32::MAX));
        let around = Surroundings {
            live,
            mutates: &summaries.mutates,
            mutating_slots: &summaries.mutating_slots,
            foreign_counts: summaries.foreign_counts,
            exit: summaries.exit,
            settled_globals: &summaries.settled_globals,
        };
        // Read once, by the first value in the block that asks.
        let windows = std::cell::OnceCell::new();
        for param in &block.params {
            if owned(func, layouts, *param) {
                of[param.0 as usize] = if decided.crossing.contains(param) {
                    Ownership::Borrowed
                } else {
                    Ownership::Produced
                };
            }
        }
        for (index, value) in block.ops.iter().enumerate() {
            // A *read* of a slot that only ever holds frame objects is one of
            // them, and there is nothing to give back. Only a read: a frame
            // object holding references still needs the walk that gives them
            // up, which is what `owned` is asking when it checks whether it has
            // any. Skipping that leaked the whole of `store-elsewhere`'s list.
            let read_from_inert = matches!(
                &func.values[value.0 as usize].kind,
                OpKind::FieldGet { object, field, .. } if decided.inert.contains(&(*object, *field))
            );
            if !owned(func, layouts, *value) || read_from_inert {
                continue;
            }
            let kind = &func.values[value.0 as usize].kind;
            let safely = || {
                let windows = windows
                    .get_or_init(|| Windows::of(func, &block.ops, &block.terminator, &around));
                borrows_safely(func, windows, index, *value, here, &around)
            };
            of[value.0 as usize] = if decided.takes.contains(value) {
                Ownership::Taken
            } else if let OpKind::Call {
                callee: super::Callee::Direct(name) | super::Callee::External(name),
                ..
            } = kind
            {
                // A call that hands back one of its arguments hands back
                // something this function is already holding, so there is
                // nothing to take and nothing to give up -- when the borrow can
                // be proved safe.
                //
                // `External` as well as `Direct`, because the runtime is where
                // most of these are: `set` and `add` and `fill` and `reverse`
                // return their receiver, and no pass reads their bodies. They
                // are named in `RUNTIME_HANDS_BACK` instead.
                //
                // When it cannot, the caller takes one of its own. `Produced`
                // would be wrong and is a use-after-free: the callee stops
                // retaining *unconditionally*, so there is no reference here to
                // have been produced.
                //
                // And one that returns a stack-rooted handle with no count
                // (`Summaries::returns_from_the_stack`) hands back something
                // this frame now holds on the stack.
                if summaries.stack_returns.contains(name) {
                    Ownership::Borrowed
                } else if arrives_owned(kind, summaries) {
                    Ownership::Produced
                } else if safely() {
                    Ownership::Borrowed
                } else {
                    Ownership::Copied
                }
            } else if let OpKind::Call {
                callee: super::Callee::Native(_),
                ..
            } = kind
                && func.values[value.0 as usize].ty.counting().is_some()
            {
                // A counted handle a foreign function returns is +1 only when
                // the declaration says so (ARC's `alloc`/`new`/`copy`/
                // `mutableCopy`/`init`). Otherwise it is borrowed from the
                // callee, which for Objective-C means from the autorelease
                // pool, and keeping it takes a reference of our own.
                //
                // **A borrowed result nobody reads is not touched**, as ARC
                // does not touch one: the pool that holds it gives it back.
                // Retaining it anyway is a retain and a release for nothing
                // on every call that ignores its result, and worse when the
                // result is not an object at all: `performSelector:withObject:`
                // on a `void` method answers whatever the return register
                // held, and `objc_retain` of that ended the process.
                //
                // **Nor one the host keeps alive on the stack**
                // (`Family::stack_rooted`): there the value is alive for as
                // long as the program holds it in the frame, so it is
                // borrowed for as long as it is read, and counted only
                // where it leaves the frame -- a store, a capture, a return
                // -- as any borrowed value is.
                if arrives_owned(kind, summaries) {
                    Ownership::Produced
                } else if read.contains(value) && !stack_rooted(func, *value) {
                    Ownership::Copied
                } else {
                    Ownership::Borrowed
                }
            } else if views_borrow(func, *value, decided.crossing) {
                Ownership::Borrowed
            } else if produces_owned(kind) {
                Ownership::Produced
            } else if (is_load(kind) || repackages(kind))
                && (decided.crossing.contains(value)
                    || repackages_a_crossing_borrow(func, *value, decided.crossing)
                    || safely()
                    // A handle the host keeps alive on the stack needs no
                    // count of its own to survive its container letting go.
                    || stack_rooted(func, *value))
            {
                Ownership::Borrowed
            } else {
                Ownership::Copied
            };
        }
    }
}

/// The parameters its callers were told it takes over (`Summaries::consumes`),
/// so the callee and every caller answer from one derivation.
fn kept_parameters(func: &Func, summaries: &Summaries) -> rustc_hash::FxHashSet<ValueId> {
    let parameters = func.parameter_values().unwrap_or_default();
    summaries
        .consumes
        .get(&func.name)
        .into_iter()
        .flatten()
        .filter_map(|slot| parameters.get(*slot as usize).copied().flatten())
        .collect()
}

/// Hold each anchor live as long as anything may lean on it: through its
/// call's region where it has one, or to every exit.
fn hold_anchors(
    func: &Func,
    anchors: &rustc_hash::FxHashSet<ValueId>,
    regions: &mut CallRegions<'_>,
    live: &mut liveness::Liveness,
) {
    for &anchor in anchors {
        match regions.value_held_through(anchor) {
            Some(through) if !func.blocks[0].ops.contains(&anchor) => {
                live.hold_through(func, anchor, |block| through.contains(&block));
            }
            _ => live.hold_to_every_exit(func, anchor),
        }
    }
}

/// Work out who owns what.
///
/// Takes liveness by `&mut` because it changes it: an anchor has to outlive
/// whatever borrows from it, and stretching its live range here -- rather than
/// where releases are placed -- is what keeps every rule that reads liveness
/// agreeing about it. Two rules disagreeing about one value is how a reference
/// gets consumed twice, and this file exists because that happened three times.
#[must_use]
pub(super) fn analyze(
    func: &Func,
    layouts: &[Layout],
    summaries: &Summaries,
    quiet: &taken_slots::Quiet,
    live: &mut liveness::Liveness,
) -> Map {
    let owns = kept_parameters(func, summaries);
    let mut regions = CallRegions::of(func);
    let held = owned_for_the_call(func, layouts, &mut regions);
    let vouched = summaries
        .slots
        .parameters
        .get(&func.name)
        .cloned()
        .unwrap_or_default();
    let inputs = &summaries.slots.inputs[&func.name];
    let entering = freshness(
        func,
        layouts,
        &summaries.harmless,
        &vouched,
        &summaries.slots.returned,
        inputs,
    )
    .entering;
    let (initializing, still_zero) = initializing_stores(
        func,
        layouts,
        &entering,
        &summaries.harmless,
        &summaries.starts_zero,
        &summaries.slots.returned,
        inputs,
    );
    // A foreign counted handle a name still holds, which is an anchor for a
    // reason *no* analysis here can see. See `held_to_the_end`. Stretched
    // first, because a borrow's window is read from liveness and has to see
    // every value at its full length.
    for (handle, through) in held_to_the_end(func, &mut regions, live) {
        live.hold_through(func, handle, |block| through.contains(&block));
    }
    let SlotOwnership {
        borrows,
        mut take_pairs,
    } = slot_ownership(func, layouts, summaries, &held, &initializing, &owns, live);
    hold_anchors(func, &anchors(func, &borrows, &held), &mut regions, live);
    // Last, since an anchor held to an exit holds its count past any store.
    let closings = taken_slots::settle(
        func,
        live,
        &taken_slots::Around {
            quiet,
            exit: summaries.exit,
            foreign_counts: summaries.foreign_counts,
            initializing: &initializing,
        },
        &mut take_pairs,
    );

    let live = &*live;
    let hands_over = handing_over(func, summaries);
    let inert = inert_slots(func, layouts, &summaries.harmless);
    let absent = nulls(func);
    let takes = take_pairs.values().copied().collect();
    let settled = take_pairs.into_keys().collect();
    let mut of = vec![Ownership::Unowned; func.values.len()];

    classify(
        func,
        layouts,
        summaries,
        live,
        &Decided {
            crossing: &borrows,
            inert: &inert,
            takes: &takes,
        },
        &mut of,
    );
    // **A parameter it keeps arrives holding a reference** -- its callers were
    // told so (`Summaries::consumes`) and hand one over -- so it is owned like
    // anything produced, and dies like it: moved where a store takes it, and
    // released where it is last used otherwise. `classify` leaves every
    // parameter `Unowned`, the borrowed convention, and a kept one whose store
    // retained (a closure capturing it, read again in a loop below) was
    // released nowhere.
    for value in &owns {
        if counted(func, layouts, *value) {
            of[value.0 as usize] = Ownership::Produced;
        }
    }
    if eliding() {
        prefer_rename_moves(
            &Transfers {
                func,
                layouts,
                live,
            },
            &hands_over,
            !summaries.returns_from_the_stack(&func.name),
            &mut of,
        );
    }
    // What a cohort's region made, and what is loaded out of it, is immortal
    // until the region's reset, which its handle's last hold places
    // (`regions::place_cohorts`): no count to change, and no release that
    // could land after the reset.
    for value in super::regions::region_local(func) {
        of[value.0 as usize] = Ownership::Unowned;
    }

    Map {
        of,
        settled,
        closings,
        initializing,
        nulls: absent,
        inert: inert.clone(),
        still_zero,
        owns,
        hands_over,
    }
}

/// Insert retains and releases across a program.
/// Which functions can overwrite a slot, directly or through anything they call.
///
/// # Why a borrow needs this
///
/// A reference read out of a slot belongs to that slot, and stays good while
/// the slot still holds it. `borrows_safely` therefore gives up the moment a
/// call falls between a load and its use, and its comment says why: *"Ruling
/// that out needs to know what a callee can reach, which is a larger analysis
/// than this one."* This is that analysis, in the smallest form that answers
/// the question.
///
/// A callee that stores nothing cannot overwrite the slot. It cannot free the
/// container either: under this module's convention a parameter is *borrowed*,
/// so a callee releases only what it owns, and the container is owned by
/// whatever the caller read it from. So "stores nothing, transitively" is
/// exactly the property a borrow needs to survive a call.
///
/// # Why the lattice is a boolean
///
/// `hir::interprocedural` needs widening because a range has infinite height.
/// This has two values, so the least fixpoint from "stores nothing" terminates
/// in at most one pass per edge of the call graph and needs no widening.
///
/// # Where it stays conservative
///
/// A **virtual** call reaches whichever implementation the receiver has, and
/// the receiver is not known here -- so it mutates. An **external** call has no
/// body in this program, so it mutates too. That second one is coarser than it
/// needs to be: the runtime already marks its read-only helpers
/// `NTS_READS_ONLY`, and `hir::runtime` could carry that alongside the types it
/// already carries. Until it does, an external call ends a borrow.
/// What a field is called, which is how two slots are told apart.
///
/// Not by type, and this is the trap: TypeScript here is structurally typed and
/// a subclass that adds storage gets a *different* layout, so `B extends A`
/// gives `FieldSet` on a `B` and `FieldGet` on an `A` different `HirType`s --
/// while they are the same object at run time, with `A`'s fields first and at
/// the same offsets. Comparing types calls that safe and it is not.
///
/// Names answer it: a subclass inherits its base's field names, so one slot has
/// one name however it is viewed. Two unrelated classes that both have an `x`
/// are called a hazard, which loses precision and keeps the answer sound.
/// Whether a slot is one the language promises is never written again.
///
/// `Field::readonly` is semantic, not syntactic: `Readonly<T>` counts, and so
/// does a field the checker proved is only assigned in the constructor. It has
/// been computed since layouts existed and nothing has ever read it.
fn field_is_settled(func: &Func, layouts: &[Layout], object: ValueId, field: u32) -> bool {
    let HirType::Managed(ManagedType::Object(id)) = &func.values[object.0 as usize].ty else {
        return false;
    };
    layouts
        .iter()
        .find(|layout| layout.types.contains(id))
        .and_then(|layout| layout.fields.get(field as usize))
        .is_some_and(|field| field.readonly)
}

fn field_name<'a>(
    func: &Func,
    layouts: &'a [Layout],
    object: ValueId,
    field: u32,
) -> Option<&'a str> {
    let HirType::Managed(ManagedType::Object(id)) = &func.values[object.0 as usize].ty else {
        return None;
    };
    let layout = layouts.iter().find(|layout| layout.types.contains(id))?;
    layout
        .fields
        .get(field as usize)
        .and_then(|field| field.name.public_name())
}

/// Whether a borrow of this load is good for the whole function.
///
/// `borrows_safely` answers one block at a time and opens with `dies_in`, so a
/// value used after its own block keeps a count however harmless it is. That is
/// most of what `awfy-towers` and `awfy-nbody` still pay: `pushDisk` reads
/// `this.piles` in its first block and writes through it in its last, and
/// `advance` reads `this.bodies` once and uses it all the way down.
///
/// The question those need is not "is this block quiet" but "can *anything*
/// here reach the slot". A store can only name a field of the same index in
/// the same containing type, or -- for an element -- any array at all, because
/// two arrays cannot be told apart here. If no store in the function qualifies
/// and no call mutates, the borrow is good everywhere and the block structure
/// stops mattering.
///
/// # What the container may be
///
/// A borrow is alive because its container's slot still holds it, so the
/// container has to be alive for the whole borrow. A parameter is, for free:
/// the caller holds a reference for the length of the call and this module
/// never releases one.
///
/// A value the function allocated is not, for free -- it can die here, and the
/// borrow with it. It can be *made* to be, which is what [`owned_for_the_call`] and
/// `hold_to_every_exit` are between them. That is not a detail: refusing it
/// meant every walk over a list a function built itself paid full price, which
/// `local-anchor` measures at 0 of 85 against `traversal`'s 40% for the same
/// loop over a list handed in as a parameter.
/// What a borrow stands on: what may anchor it, and what can still run after it.
///
/// `settled` and `owned` mean opposite things and are both anchors. `settled`
/// holds borrows -- a container that is one is alive for whatever reason its
/// own anchor is. `owned` holds values the frame is keeping anyway, whose live
/// range this pass stretches to every exit so that borrowing from them is safe.
///
/// `reaches` is the other half. A borrow can only be invalidated by something
/// that runs *after* it, so nothing outside the blocks reachable from where it
/// starts can end it. `exposure` narrows that to the points a borrow is still
/// read at; see [`Exposure`].
struct Standing<'a> {
    settled: &'a rustc_hash::FxHashSet<ValueId>,
    owned: &'a rustc_hash::FxHashSet<ValueId>,
    settled_globals: &'a rustc_hash::FxHashSet<u32>,
    /// Which block defines each value.
    defined_in: &'a [Option<usize>],
    /// Which blocks each block can reach, itself included when it is in a loop.
    reaches: &'a [rustc_hash::FxHashSet<usize>],
    /// Where each value is live, and what there can end a borrow.
    exposure: &'a Exposure<'a>,
}

/// Which block each value is defined in, and which blocks each block reaches.
///
/// The second is a transitive closure over successors, computed once per
/// function. Functions here are small enough that a breadth-first walk per
/// block is cheaper than being clever, and the walk is what `verify` already
/// does with dominators next door.
fn control_flow(func: &Func) -> (Vec<Option<usize>>, Vec<rustc_hash::FxHashSet<usize>>) {
    let mut defined_in = vec![None; func.values.len()];
    for (at, block) in func.blocks.iter().enumerate() {
        for value in block.params.iter().chain(block.ops.iter()) {
            defined_in[value.0 as usize] = Some(at);
        }
    }
    let mut reaches = Vec::with_capacity(func.blocks.len());
    for start in &func.blocks {
        let mut seen = rustc_hash::FxHashSet::default();
        let mut queue = start.terminator.successors();
        while let Some(block) = queue.pop() {
            let at = block.0 as usize;
            if at >= func.blocks.len() || !seen.insert(at) {
                continue;
            }
            queue.extend(func.blocks[at].terminator.successors());
        }
        reaches.push(seen);
    }
    (defined_in, reaches)
}

/// A foreign counted handle whose release belongs at the function's end rather
/// than at its last *read*.
///
/// **The dependency this exists for is not in the IR and cannot be.** A
/// `GtkTextIter` points into its buffer's btree without taking a reference --
/// GTK's documented contract is that the caller keeps the buffer alive -- so
/// `buffer.get_bounds(start, end)` makes `start` and `end` depend on `buffer`
/// with nothing in the HIR saying so. Under `--rc` the buffer's last read was
/// `get_text`, its release landed on the edge after it, GTK freed the buffer, and
/// reading the iterators printed a critical under `G_DEBUG=fatal-warnings`. GJS
/// keeps the buffer while the name is reachable, and so does every other binding
/// language; this is the closest a compiler can come without an edge to follow.
///
/// So it is an **anchor** in this file's sense -- *"a place alive for a reason
/// nothing here can affect"* -- and it takes the same stretch, in the same place,
/// for the reason the header of [`analyze`] gives: a rule that reads liveness and
/// a rule that changes it must not be two passes apart.
///
/// `rc::release_at_last_use` already said this in words -- *"A foreign object
/// keeps the block's end. The platform may hold it without a count and nothing
/// here can see that"* -- and it was not true, because the **edge** path releases
/// what a successor does not read and has no such filter. Stretching the range
/// fixes both without either path knowing: a value live to every exit is not dying
/// on any edge.
///
/// # Four conditions, each one a measurement
///
/// **Counted**: an uncounted handle has no release to place.
///
/// **Nothing else may be holding it.** A handle stored into a field or an array,
/// or handed to a *runtime* helper that may keep it ([`super::runtime::keeps`]),
/// belongs to that container, which gives it up when it is overwritten or freed
/// -- so stretching the temporary would make an object outlive the only thing
/// holding it. `tests/interop/macos-classes`
/// asserts that through a weak watch: `objects[0] = new NSObject()` replaces the
/// one `watched()` made, and it must read `gone`. A **native** call is not a
/// holder -- C borrows its arguments for the call, and that unrecorded borrow is
/// the entire reason this rule exists -- which is the line `Callee::Native` draws.
///
/// **An `Erase` is a holder too**, which this rule denied for one commit. A handle
/// reaches a table, an `unknown` or a field through `erase(handle)` with the erased
/// value as the argument, so the handle itself is only the `Erase` operand -- and
/// holding it to the return keeps an object alive past the entry that owned it. It
/// was left out at first because no fixture witnessed it and a guard nothing
/// reaches reads as protection; the GTK lane produced the witness the same evening
/// (`gtk-values`' `temporary` arm, a button set into a map, watched, then deleted,
/// which must read `gone`), and `tests/interop/macos-classes` will produce the
/// Objective-C one as soon as such a handle stops being boxed on its way in.
///
/// **Defined outside every cycle.** A handle made in a loop keeps today's
/// placement: one `ValueId` stands for every iteration's handle, so holding it to
/// the exit would release the last and leak the rest. What it wants is the end of
/// its *iteration*, which is a different change with a different fixture;
/// `tests/interop/gtk-iter-lifetime/escape` records that the
/// invisible-dependency problem is not fully closed.
///
/// **Its definition dominates every exit it reaches.** The value is held through
/// the blocks its definition reaches and dominates
/// ([`liveness::Liveness::hold_through`]), so a release lands in each exit among
/// them -- and in a **resumed** function, whose entry dispatches to one state per
/// suspension, a value defined in one state's block is not available at an exit
/// reached from another. Without this guard `verify` answered `NotDominated {
/// func: "use__resume", … }` eighteen times for one test. The same guard
/// `super::undominated_names` applies to a frame object's names, through the same
/// dominator walk.
///
/// **Or the exit is entered without it.** An exit the definition reaches and
/// does not dominate holds nothing of the handle's when neither the handle nor
/// anything that names it is live into it or handed to it: the handle is given
/// back on each edge into that exit, where the call ends on that path. A
/// function's shared string-length throw, made at its first guard, is that
/// exit for every handle made after the guard; refusing it released gtk-gir's
/// input stream at its last read, before the read through its views (#1711).
/// An exit that does receive a name -- a view of the handle as a block
/// parameter -- still refuses.
///
/// **Every exit it reaches, not every exit.** An exit the definition does not
/// reach has nothing to release, and asking for all of them made the rule a
/// dead letter in Windows Runtime code: every `@ntsHresult` call branches to a
/// throwing exit on failure, so a handle made after any call dominated none of
/// the exits before it -- `new StackPanel()` after a `get_Title`, or after an
/// early `return`. Its release then followed its last *read*, and
/// `panel.children.size` released the panel between `get_Children` and
/// `get_Size`: XAML clears a destroyed panel's children, and the size read 0
/// (winui-hello's `replaced` arm, under rc only).
fn held_to_the_end(
    func: &Func,
    regions: &mut CallRegions<'_>,
    live: &liveness::Liveness,
) -> Vec<(ValueId, rustc_hash::FxHashSet<usize>)> {
    let held_by_something: rustc_hash::FxHashSet<ValueId> = func
        .values
        .iter()
        .flat_map(|op| match &op.kind {
            OpKind::FieldSet { value, .. } | OpKind::ArraySet { value, .. } => vec![*value],
            // **An erased handle is held by the slot it is erased into.** A
            // handle reaches a table, an `unknown` or a field through
            // `erase(handle)` and the erased value as the argument, so the
            // handle itself is only this operand -- and holding it to the
            // return would keep an object alive past the entry that owned it.
            // The GTK lane's `gtk-values` `temporary` arm is the witness:
            // `m.set("t", new GtkButton())`, watched, then deleted, must read
            // `gone`. It is also the half that makes their
            // `release_at_last_use` exemption reachable -- an erased
            // temporary's release belongs at its last use, which is ARC's
            // end-of-statement, and this rule must not hold it past that.
            //
            // **Back through the `Convert` views, because the owner is not the
            // operand.** `new GtkButton()` is `gtk_button_new() : GtkWidget*`
            // then `convert : GtkButton*` then `erase`, so the value that owns
            // the reference is two steps behind the `Erase`. Marking only the
            // operand leaves the owner unheld and holds it to the return, which
            // is the GTK lane's `temporary` arm reading `alive`. `liveness`
            // walks the same chain for the same reason -- see its `viewed` map,
            // *"a counted handle converted to a type nothing counts is read
            // through the conversion afterwards, which holds no reference"*.
            OpKind::Erase { value, .. } => {
                let mut chain = vec![*value];
                let mut at = *value;
                while let OpKind::Convert(inner) | OpKind::FieldView { value: inner, .. } =
                    func.values[at.0 as usize].kind
                {
                    chain.push(inner);
                    at = inner;
                }
                chain
            }
            OpKind::Call { callee, args, .. } => match callee {
                // A native call *borrows* its arguments for the call, and that
                // unrecorded borrow is the whole reason this rule exists -- except
                // for the parameters whose reference it takes over. `alloc()` then
                // `init(o)` is Objective-C's two-step, and `init` consumes its
                // receiver: holding the `alloc` result to the end leaves a second
                // reference to the *same object* alive, so
                // `tests/interop/macos-classes`' map entry read `alive` where it
                // must read `gone`. See `native::Function::consumes`.
                super::Callee::Native(function) => function
                    .consumes
                    .iter()
                    .filter_map(|at| args.get(*at).copied())
                    .collect(),
                // A runtime helper holds what `runtime::keeps` says it may
                // keep past the call -- every argument, where it says
                // nothing, which fails late rather than early. One it only
                // reads is no holder: `nts_com_query(button, iid)` answers a
                // reference of its own and keeps none of the button's, and
                // taking it for a holder released every COM object a function
                // asked for another interface at that read. winui-hello's
                // `rebuilt` arm is the witness: the button went before its
                // automation peer, which holds it weakly, could press it.
                super::Callee::External(name) => match super::runtime::keeps(name) {
                    Some(kept) => kept
                        .iter()
                        .filter_map(|at| args.get(*at).copied())
                        .collect(),
                    None => args.clone(),
                },
                _ => args.clone(),
            },
            _ => Vec::new(),
        })
        .collect();
    let mut found = Vec::new();
    for (at, op) in func.values.iter().enumerate() {
        if op.ty.counting().is_none() {
            continue;
        }
        let value = ValueId(u32::try_from(at).unwrap_or(u32::MAX));
        if held_by_something.contains(&value) {
            continue;
        }
        if let Some(through) = regions.handle_held_through(value, live) {
            found.push((value, through));
        }
    }
    found
}

/// Where a value made once per call can be held until the call ends.
///
/// A value defined in a block outside every cycle names one object for the
/// whole call. When that block dominates every exit it reaches, the value is
/// available at each of them, so its live range can be stretched through the
/// blocks it reaches and dominates ([`liveness::Liveness::hold_through`]) and
/// released at those exits. The entry block is the plain case, reaching and
/// dominating everything; a block behind the entry's first branch, such as the
/// generic body behind a `#whole` guard or anything past an early return, is
/// the same case one step in.
///
/// **An exit entered without the value** is the one other case, and only for
/// a counted foreign handle ([`Self::handle_held_through`]). A function's
/// shared string-length throw (`lower::string_lengths`) is made at its first
/// guard, so a handle made after that guard reaches it and does not dominate
/// it. Where neither the handle nor anything that names it -- a view of it, or
/// a block parameter some edge hands it to -- is live into that exit or
/// handed to it, the exit reads nothing of the handle's: the handle is held
/// through the blocks it dominates and given back on each edge into the exit
/// (`rc`'s edge release), which is where the call ends on that path. Before
/// this, such a handle fell back to a release at its last read (#1711).
struct CallRegions<'a> {
    func: &'a Func,
    exits: Vec<BlockId>,
    idom: Vec<Option<BlockId>>,
    defined_in: Vec<Option<BlockId>>,
    /// Per block, once asked: the region a value it defines is held through.
    held: rustc_hash::FxHashMap<BlockId, Option<Region>>,
    /// Per value, once the first handle asks: what names it directly -- a
    /// `Convert` or `FieldView` of it, or a block parameter an edge hands it
    /// to.
    named_by: Option<Vec<Vec<ValueId>>>,
}

/// What a block outside every cycle reaches.
struct Region {
    /// The blocks it reaches and dominates.
    through: rustc_hash::FxHashSet<usize>,
    /// The exits it reaches and does not dominate.
    entered_apart: Vec<BlockId>,
}

impl<'a> CallRegions<'a> {
    fn of(func: &'a Func) -> Self {
        let exits = func
            .blocks
            .iter()
            .enumerate()
            .filter(|(_, block)| block.terminator.successors().is_empty())
            .map(|(at, _)| BlockId(u32::try_from(at).unwrap_or(0)))
            .collect();
        let mut defined_in: Vec<Option<BlockId>> = vec![None; func.values.len()];
        for (index, block) in func.blocks.iter().enumerate() {
            let at = BlockId(u32::try_from(index).unwrap_or(0));
            for value in block.ops.iter().chain(&block.params) {
                if let Some(slot) = defined_in.get_mut(value.0 as usize) {
                    *slot = Some(at);
                }
            }
        }
        let reachable = super::verify::reachable_blocks(func);
        let idom = super::verify::dominators(func, &reachable);
        Self {
            func,
            exits,
            idom,
            defined_in,
            held: rustc_hash::FxHashMap::default(),
            named_by: None,
        }
    }

    fn dominates(&self, over: BlockId, under: BlockId) -> bool {
        let mut at = Some(under);
        while let Some(block) = at {
            if block == over {
                return true;
            }
            at = self.idom[block.0 as usize];
        }
        false
    }

    /// The blocks a value is held through, or `None` when it may name more
    /// than one object in a call or an exit it reaches can be entered
    /// without it.
    fn value_held_through(&mut self, value: ValueId) -> Option<&rustc_hash::FxHashSet<usize>> {
        let region = self.region_of(value)?;
        region.entered_apart.is_empty().then_some(&region.through)
    }

    /// [`Self::value_held_through`] for a counted foreign handle, which also
    /// accepts an exit it reaches and does not dominate where nothing that
    /// names it is live in or handed in (see [`CallRegions`]).
    fn handle_held_through(
        &mut self,
        handle: ValueId,
        live: &liveness::Liveness,
    ) -> Option<rustc_hash::FxHashSet<usize>> {
        let apart = self.region_of(handle)?.entered_apart.clone();
        if !apart.is_empty() {
            let names = self.names_of(handle);
            for exit in apart {
                let block = &self.func.blocks[exit.0 as usize];
                if block.params.iter().any(|param| names.contains(param))
                    || live.live_in(exit).iter().any(|value| names.contains(value))
                {
                    return None;
                }
            }
        }
        self.region_of(handle).map(|region| region.through.clone())
    }

    fn region_of(&mut self, value: ValueId) -> Option<&Region> {
        let block = self.defined_in.get(value.0 as usize).copied().flatten()?;
        if !self.held.contains_key(&block) {
            let region = self.held_from(block);
            self.held.insert(block, region);
        }
        self.held.get(&block).and_then(Option::as_ref)
    }

    /// The value and everything that names it, transitively.
    fn names_of(&mut self, value: ValueId) -> rustc_hash::FxHashSet<ValueId> {
        let func = self.func;
        let named_by = self.named_by.get_or_insert_with(|| {
            let mut named_by = vec![Vec::new(); func.values.len()];
            for block in &func.blocks {
                for &id in &block.ops {
                    if let OpKind::Convert(inner) | OpKind::FieldView { value: inner, .. } =
                        func.values[id.0 as usize].kind
                    {
                        named_by[inner.0 as usize].push(id);
                    }
                }
                let edges: Vec<(BlockId, &[ValueId])> = match &block.terminator {
                    super::Terminator::Jump { target, args } => vec![(*target, args)],
                    super::Terminator::Branch {
                        then_target,
                        then_args,
                        else_target,
                        else_args,
                        ..
                    } => vec![(*then_target, then_args), (*else_target, else_args)],
                    super::Terminator::Return(_)
                    | super::Terminator::Unreachable
                    | super::Terminator::FellThrough => Vec::new(),
                };
                for (target, args) in edges {
                    let params = &func.blocks[target.0 as usize].params;
                    for (arg, param) in args.iter().zip(params) {
                        named_by[arg.0 as usize].push(*param);
                    }
                }
            }
            named_by
        });
        let mut names = rustc_hash::FxHashSet::default();
        let mut queue = vec![value];
        while let Some(at) = queue.pop() {
            if names.insert(at) {
                queue.extend(named_by[at.0 as usize].iter().copied());
            }
        }
        names
    }

    fn held_from(&self, block: BlockId) -> Option<Region> {
        if self.exits.is_empty() || super::loops::in_a_cycle(self.func, block) {
            return None;
        }
        let mut reached = rustc_hash::FxHashSet::default();
        let mut queue = vec![block];
        while let Some(at) = queue.pop() {
            if reached.insert(at.0 as usize) {
                queue.extend(self.func.blocks[at.0 as usize].terminator.successors());
            }
        }
        let entered_apart = self
            .exits
            .iter()
            .filter(|exit| reached.contains(&(exit.0 as usize)) && !self.dominates(block, **exit))
            .copied()
            .collect();
        reached.retain(|at| self.dominates(block, BlockId(u32::try_from(*at).unwrap_or(0))));
        Some(Region {
            through: reached,
            entered_apart,
        })
    }
}

/// Whether a container is alive for a reason nothing here can affect.
///
/// A parameter is, because the caller holds it. One that is itself a settled
/// borrow is, one step up, and the chain ends at a parameter -- so `bodies[i]`
/// qualifies once `bodies` does, which is the shape `NBodySystem#advance` is
/// made of. An owned local is, because this pass stretches its live range to
/// every exit; see [`owned_for_the_call`].
fn anchored(func: &Func, standing: &Standing<'_>, container: ValueId) -> bool {
    matches!(func.values[container.0 as usize].kind, OpKind::Param(_))
        || standing.settled.contains(&container)
        || standing.owned.contains(&container)
}

/// Values an initializing store has put inside something anchored.
///
/// After `c.f = v` where `c` is anchored and the slot was zero, `v` is reachable
/// from whatever anchors `c`, and is alive for exactly as long. An initializing
/// store adds an edge and removes none, so the only thing that could take `v`
/// away again is a store over a slot that was *not* zero -- which is what
/// [`slot_survives`] goes on to rule out, for as long as `v` or anything
/// resting on it is read.
///
/// This is what lets the link a list has just been extended with travel on as a
/// borrow. `made` is stored into `tail.next` before it is carried round the
/// loop, so by the time the edge takes it the list already holds it, and the
/// retain that edge was doing was for a reference the list had.
fn housed_anchor(
    func: &Func,
    layouts: &[Layout],
    standing: &Standing<'_>,
    value: ValueId,
) -> Option<ValueId> {
    let stores = standing.exposure.housed.get(&value)?;
    let resting = standing.exposure.resting_on(standing.settled, value);
    stores.iter().find_map(|&(store, container, field)| {
        (anchored(func, standing, container)
            && slot_survives(func, layouts, standing, container, field, store, &resting))
        .then_some(container)
    })
}

/// Whether a slot goes on holding what it holds for as long as `resting` --
/// the borrow and everything resting on it ([`Exposure::resting_on`]) -- is
/// still read.
///
/// **The window is liveness's.** Record 0024 puts the invariant as "the anchor
/// slot is written between the borrow and a use", and the points between a
/// borrow and a use are exactly the points liveness calls it live. A store
/// where nothing resting on the slot is live again cannot be observed. This
/// asked for every operation in every block reachable from the borrow
/// instead, and in a loop that is the whole loop: `cyclic-churn` reads
/// `ring[slot].child.parent` across its null checks and only then overwrites
/// `ring[slot]`, and the overwrite, reachable round the back edge, cost each
/// of the four reads a retain and a release, 15,872 counting operations a call.
///
/// A loop needs nothing of its own. A value defined in it names a new object
/// each time round and is dead before it is defined again, unless a block
/// parameter carries it, and then that parameter rests on it and its liveness
/// is part of the window.
///
/// The window is also kept to the blocks reachable from `from` (its own block
/// included), which is what it was before. For a load that changes nothing --
/// whatever rests on it is defined after it -- but for a value an initializing
/// store houses ([`housed_anchor`]) it keeps the window to after the store.
fn slot_survives(
    func: &Func,
    layouts: &[Layout],
    standing: &Standing<'_>,
    container: ValueId,
    from_field: Option<u32>,
    from: ValueId,
    resting: &[ValueId],
) -> bool {
    let watched = Watched {
        field: from_field,
        ours: from_field.and_then(|field| field_name(func, layouts, container, field)),
        // A borrow out of a `readonly` slot cannot be ended by a call. No
        // callee can write the slot -- that is what the word means -- so the
        // reference the load found is still held by a container this borrow
        // already required to be alive, and one call cannot take it away.
        // Without this, any call that stores *anything* ends the borrow, which
        // is how a field the checker proved constant came to be counted once
        // per read.
        settled: from_field.is_some_and(|field| field_is_settled(func, layouts, container, field)),
    };
    let home = standing.defined_in.get(from.0 as usize).copied().flatten();
    let after = |block: usize| {
        home.is_none_or(|home| block == home || standing.reaches[home].contains(&block))
    };
    resting
        .iter()
        .all(|&value| standing.exposure.quiet_while_live(value, &after, &watched))
}

/// The slot a borrow was read from, as [`Effects::ends`] asks about it.
struct Watched<'a> {
    /// The field, or `None` for an element.
    field: Option<u32>,
    /// The field's name, which is how two slots are told apart
    /// ([`field_name`]); `None` where no layout names it.
    ours: Option<&'a str>,
    /// A `readonly` field, which no call can write.
    settled: bool,
}

/// Where each value is live, and what can end a borrow at each operation.
///
/// Built once per function and read by every borrow [`slot_ownership`]
/// weighs, on every pass of its fixpoint: one walk over the ops and over
/// liveness's sets, rather than one walk over the function per borrow. What a
/// borrow costs after that is a lookup per block its window covers.
struct Exposure<'a> {
    live: &'a liveness::Liveness,
    /// Each placed value's block, and its position there; `None` for a block
    /// parameter, which is defined before every op.
    placed: Vec<Option<(usize, Option<usize>)>>,
    /// Per block, the last op that reads each value.
    last_read: Vec<rustc_hash::FxHashMap<ValueId, usize>>,
    /// Per block, what its terminator reads.
    terminator_reads: Vec<rustc_hash::FxHashSet<ValueId>>,
    /// The blocks each value that may rest on a borrow is live into. With the
    /// block that defines it, these are the blocks it is available in.
    live_into: rustc_hash::FxHashMap<ValueId, Vec<usize>>,
    /// Per block, what its ops can end.
    effects: Vec<Effects<'a>>,
    /// The ops that read each value.
    users: rustc_hash::FxHashMap<ValueId, Vec<ValueId>>,
    /// The block parameters each value is handed to.
    handed_to: rustc_hash::FxHashMap<ValueId, Vec<ValueId>>,
    /// The initializing stores of each value: the store, its container and the
    /// field, `None` for an element.
    housed: rustc_hash::FxHashMap<ValueId, Vec<(ValueId, ValueId, Option<u32>)>>,
}

/// How many kinds of op [`Effects`] tells apart.
const EFFECT_KINDS: usize = 6;

/// What one block's ops can end, as running counts: `counts[i]` covers the
/// ops before position `i`, so any stretch of them is a subtraction.
struct Effects<'a> {
    counts: Vec<[u32; EFFECT_KINDS]>,
    /// The positions of stores into a named field, by name.
    named: rustc_hash::FxHashMap<&'a str, Vec<usize>>,
}

impl Effects<'_> {
    /// A call that can store, or one whose callee is not known: ends every
    /// borrow but one out of a `readonly` field.
    const CALL: usize = 0;
    /// A runtime helper that may store or release: ends an element borrow.
    const ELEMENT_HELPER: usize = 1;
    /// ... and one that may also write a field (not `keeps_field_borrows`).
    const FIELD_HELPER: usize = 2;
    const ELEMENT_STORE: usize = 3;
    const FIELD_STORE: usize = 4;
    /// A store into a field no layout names, which may be any field.
    const UNNAMED_FIELD_STORE: usize = 5;

    /// What one op can end: the kinds it counts as, and the name of the field
    /// it stores into, when a layout names it.
    fn of<'n>(
        func: &Func,
        layouts: &'n [Layout],
        summaries: &Summaries,
        kind: &OpKind,
    ) -> ([bool; EFFECT_KINDS], Option<&'n str>) {
        let mut ends = [false; EFFECT_KINDS];
        let mut name = None;
        match kind {
            OpKind::Call {
                callee: super::Callee::Direct(callee),
                ..
            } => {
                ends[Self::CALL] =
                    summaries.mutates.contains(callee) && !summaries.harmless.contains(callee);
            }
            // A runtime helper that runs no program code and writes no field
            // (`keeps_field_borrows`) cannot end a field borrow, the rule
            // `borrows_safely` applies block by block; the container's life is
            // `anchored`'s question, already answered. An element borrow it
            // can end -- such a helper may release the elements it replaces.
            // One that stores nothing and releases nothing ends neither: a
            // table read with a key read out of an array (`counts[words[i]]`)
            // took a retain and a release of the key per lookup, a fifth of
            // `record-word-counts`. Nor does a write of a table, whose storage
            // no borrow rests on: the key of `counts.set(w, ...)`, carried
            // past the `??` of an update to the write, was retained and
            // released per round, 7% of `map-entries-top-k`.
            OpKind::Call {
                callee: super::Callee::External(callee),
                ..
            } => {
                let effect =
                    HelperEffect::of(kind, callee, summaries.exit, summaries.foreign_counts);
                ends[Self::ELEMENT_HELPER] = effect != HelperEffect::Nothing;
                ends[Self::FIELD_HELPER] = effect == HelperEffect::Every;
            }
            OpKind::Call { .. } => ends[Self::CALL] = true,
            OpKind::FieldSet { object, field, .. } => {
                ends[Self::FIELD_STORE] = true;
                name = field_name(func, layouts, *object, *field);
                ends[Self::UNNAMED_FIELD_STORE] = name.is_none();
            }
            OpKind::ArraySet { .. } => ends[Self::ELEMENT_STORE] = true,
            _ => {}
        }
        (ends, name)
    }

    /// Whether an op from position `lo` to `hi`, both included, can end a
    /// borrow of `watched`.
    fn ends(&self, lo: usize, hi: usize, watched: &Watched<'_>) -> bool {
        let any = |kind: usize| self.counts[hi + 1][kind] > self.counts[lo][kind];
        let calls = |helper: usize| !watched.settled && (any(Self::CALL) || any(helper));
        match (watched.field, watched.ours) {
            (None, _) => calls(Self::ELEMENT_HELPER) || any(Self::ELEMENT_STORE),
            // A layout this cannot find is a slot it cannot rule out.
            (Some(_), None) => calls(Self::FIELD_HELPER) || any(Self::FIELD_STORE),
            (Some(_), Some(ours)) => {
                calls(Self::FIELD_HELPER)
                    || any(Self::UNNAMED_FIELD_STORE)
                    || self.named.get(ours).is_some_and(|at| {
                        let first = at.partition_point(|&position| position < lo);
                        at.get(first).is_some_and(|&position| position <= hi)
                    })
            }
        }
    }
}

/// Whether a value may rest on a borrow ([`Exposure::resting_on`]): it is
/// not a copy of a scalar, and does not arrive with a reference of its own.
///
/// Not "may hold a reference": a `StringView` is a native pointer into the
/// string it lends, holding no count, and a borrow it was lent from has to
/// outlive the call that reads it. Whose window ended at the view, a callback
/// that call ran could overwrite the slot and free the string while C read it
/// (`tests/interop/native-string-view-lend`). The line is the one
/// `rc`'s `Leaning` draws: a scalar is a copy, and anything else leans on
/// what it was made from.
fn may_rest(func: &Func, summaries: &Summaries, value: ValueId) -> bool {
    let op = &func.values[value.0 as usize];
    !op.ty.is_scalar()
        && !matches!(op.ty, HirType::Void | HirType::Never)
        && !arrives_owned(&op.kind, summaries)
}

/// The block parameters each value is handed to, by the edges that pass it.
fn handed_to(func: &Func) -> rustc_hash::FxHashMap<ValueId, Vec<ValueId>> {
    let mut handed: rustc_hash::FxHashMap<ValueId, Vec<ValueId>> = rustc_hash::FxHashMap::default();
    for block in &func.blocks {
        let edges: Vec<(BlockId, &Vec<ValueId>)> = match &block.terminator {
            super::Terminator::Jump { target, args } => vec![(*target, args)],
            super::Terminator::Branch {
                then_target,
                then_args,
                else_target,
                else_args,
                ..
            } => vec![(*then_target, then_args), (*else_target, else_args)],
            _ => Vec::new(),
        };
        for (target, args) in edges {
            let Some(receiving) = func.blocks.get(target.0 as usize) else {
                continue;
            };
            for (arg, param) in args.iter().zip(&receiving.params) {
                handed.entry(*arg).or_default().push(*param);
            }
        }
    }
    handed
}

impl<'a> Exposure<'a> {
    fn of(
        func: &Func,
        layouts: &'a [Layout],
        summaries: &Summaries,
        live: &'a liveness::Liveness,
        initializing: &rustc_hash::FxHashSet<ValueId>,
    ) -> Self {
        let mut placed = vec![None; func.values.len()];
        let mut last_read = Vec::with_capacity(func.blocks.len());
        let mut terminator_reads = Vec::with_capacity(func.blocks.len());
        let mut effects = Vec::with_capacity(func.blocks.len());
        let mut users: rustc_hash::FxHashMap<ValueId, Vec<ValueId>> =
            rustc_hash::FxHashMap::default();
        let mut housed: rustc_hash::FxHashMap<ValueId, Vec<(ValueId, ValueId, Option<u32>)>> =
            rustc_hash::FxHashMap::default();
        let mut live_into: rustc_hash::FxHashMap<ValueId, Vec<usize>> =
            rustc_hash::FxHashMap::default();
        for (at, block) in func.blocks.iter().enumerate() {
            for param in &block.params {
                placed[param.0 as usize] = Some((at, None));
            }
            // Operations in a block that control never leaves. A `throw`
            // lowers to a call and an `Unreachable`, and nothing after it runs
            // -- so whatever it did, nothing observes. Guard clauses are
            // everywhere in real code, and every one of them was ending a
            // borrow for the whole function around it.
            let unobserved = matches!(block.terminator, super::Terminator::Unreachable);
            let mut reads = rustc_hash::FxHashMap::default();
            let mut counts = Vec::with_capacity(block.ops.len() + 1);
            counts.push([0; EFFECT_KINDS]);
            let mut named: rustc_hash::FxHashMap<&'a str, Vec<usize>> =
                rustc_hash::FxHashMap::default();
            for (position, &op) in block.ops.iter().enumerate() {
                placed[op.0 as usize] = Some((at, Some(position)));
                let kind = &func.values[op.0 as usize].kind;
                let rests = may_rest(func, summaries, op);
                for operand in super::operands_of(kind) {
                    if may_rest(func, summaries, operand) {
                        reads.insert(operand, position);
                        if rests {
                            users.entry(operand).or_default().push(op);
                        }
                    }
                }
                match kind {
                    OpKind::FieldSet {
                        object,
                        field,
                        value,
                        ..
                    } if initializing.contains(&op) => {
                        housed
                            .entry(*value)
                            .or_default()
                            .push((op, *object, Some(*field)));
                    }
                    OpKind::ArraySet { array, value, .. } if initializing.contains(&op) => {
                        housed.entry(*value).or_default().push((op, *array, None));
                    }
                    _ => {}
                }
                let mut row = *counts.last().unwrap_or(&[0; EFFECT_KINDS]);
                // A store that writes over a zero adds an edge and removes
                // none, so nothing it does can end a borrow. Without this a
                // list cannot be built without counting: the store that
                // extends the chain looks exactly like one that could cut it,
                // because both write a field called `next`.
                if !unobserved && !initializing.contains(&op) {
                    let (ends, name) = Effects::of(func, layouts, summaries, kind);
                    for (count, adds) in row.iter_mut().zip(ends) {
                        *count += u32::from(adds);
                    }
                    if let Some(name) = name {
                        named.entry(name).or_default().push(position);
                    }
                }
                counts.push(row);
            }
            let ends: rustc_hash::FxHashSet<ValueId> =
                super::operands_of_terminator(&block.terminator)
                    .into_iter()
                    .collect();
            for value in live.live_in(BlockId(u32::try_from(at).unwrap_or(u32::MAX))) {
                if may_rest(func, summaries, *value) {
                    live_into.entry(*value).or_default().push(at);
                }
            }
            last_read.push(reads);
            terminator_reads.push(ends);
            effects.push(Effects { counts, named });
        }
        Self {
            live,
            placed,
            last_read,
            terminator_reads,
            live_into,
            effects,
            users,
            handed_to: handed_to(func),
            housed,
        }
    }

    /// A value and everything that rests on it: what reads its object through
    /// it without a reference of its own, and so is good only while the slot
    /// it came from still holds it.
    ///
    /// That is what is read out of it, a view, a `StringView` or a
    /// repackaging of it, a call that hands it back, and a block parameter it
    /// is carried into that `crossing` still calls borrowed -- one that is not
    /// is counted, and its edges retain for it. Transitively:
    /// `ring[slot].child.parent` rests on `ring[slot]`. Anything made from it
    /// that [`may_rest`] says can, rather than a list: a value that takes a
    /// count of its own later only makes the window longer than it had to be.
    fn resting_on(
        &self,
        crossing: &rustc_hash::FxHashSet<ValueId>,
        value: ValueId,
    ) -> Vec<ValueId> {
        let mut seen = rustc_hash::FxHashSet::default();
        seen.insert(value);
        let mut resting = vec![value];
        let mut next = 0;
        while let Some(&at) = resting.get(next) {
            next += 1;
            for &user in self.users.get(&at).into_iter().flatten() {
                if seen.insert(user) {
                    resting.push(user);
                }
            }
            for &param in self.handed_to.get(&at).into_iter().flatten() {
                if crossing.contains(&param) && seen.insert(param) {
                    resting.push(param);
                }
            }
        }
        resting
    }

    /// Whether nothing that could end a borrow of `watched` runs, in a block
    /// `after` admits, while `value` is live.
    fn quiet_while_live(
        &self,
        value: ValueId,
        after: &impl Fn(usize) -> bool,
        watched: &Watched<'_>,
    ) -> bool {
        let home = self.placed[value.0 as usize].map(|(block, _)| block);
        home.into_iter()
            .chain(self.live_into.get(&value).into_iter().flatten().copied())
            .filter(|&block| after(block))
            .all(|block| {
                self.live_ops(value, block)
                    .is_none_or(|(lo, hi)| !self.effects[block].ends(lo, hi, watched))
            })
    }

    /// The ops of `block` that run while `value` is live, first and last
    /// included: from the block's start or the op after its definition, to
    /// the block's end where it is live out or the terminator reads it, else
    /// to its last read. The op that reads it last is inside, as it is for
    /// `borrows_safely`: a store that reads a borrow can still free it first.
    fn live_ops(&self, value: ValueId, block: usize) -> Option<(usize, usize)> {
        let length = self.effects[block].counts.len() - 1;
        let id = BlockId(u32::try_from(block).unwrap_or(u32::MAX));
        let start = match self.placed[value.0 as usize] {
            _ if self.live.live_in(id).contains(&value) => 0,
            Some((home, None)) if home == block => 0,
            Some((home, Some(position))) if home == block => position + 1,
            _ => return None,
        };
        let end = if self.live.live_out(id).contains(&value)
            || self.terminator_reads[block].contains(&value)
        {
            length.checked_sub(1)?
        } else {
            *self.last_read[block].get(&value)?
        };
        (start <= end).then_some((start, end))
    }
}

/// Values that are null on entry to each block.
///
/// A block reached only by the arm of an `x === null` test that says *yes*
/// holds a null in `x`, and releasing a null is a call and a branch to decide
/// nothing. `counted` already refuses a null that is spelled as a constant;
/// this is the one that arrives as the result of a call and is then tested,
/// which is what every `T | null` return looks like at the point it is checked.
///
/// Managed references only. For an erased value the null is a *tag*, and
/// whether the payload beside it is a reference is a different question.
///
/// Agreement across every incoming edge, because a block reached one way with a
/// proven null and another way without one has no proof at all.
fn nulls(func: &Func) -> Vec<rustc_hash::FxHashSet<ValueId>> {
    let incoming = super::loops::predecessors(func);
    (0..func.blocks.len())
        .map(|at| {
            let arriving = &incoming[at];
            let mut agreed: Option<rustc_hash::FxHashSet<ValueId>> = None;
            for (from, _) in arriving {
                let here = proves_null(func, *from, at);
                agreed = Some(match agreed {
                    None => here,
                    Some(before) => before.intersection(&here).copied().collect(),
                });
            }
            agreed.unwrap_or_default()
        })
        .collect()
}

/// What one edge's branch proves about a value being absent.
///
/// A block reached only by the arm of an `x === null` that says yes holds a null
/// in `x`. Managed references only: for an erased value the null is a *tag*, and
/// whether the payload beside it is a reference is a different question.
fn proves_null(func: &Func, from: BlockId, to: usize) -> rustc_hash::FxHashSet<ValueId> {
    proves_null_by(func, &func.blocks[from.0 as usize].terminator, to)
}

/// [`proves_null`] for the edge `terminator` takes to block `to`, with the
/// terminator in hand: a caller that has taken the blocks out asks this.
pub(super) fn proves_null_by(
    func: &Func,
    terminator: &super::Terminator,
    to: usize,
) -> rustc_hash::FxHashSet<ValueId> {
    let mut here = rustc_hash::FxHashSet::default();
    let super::Terminator::Branch {
        cond,
        then_target,
        else_target,
        ..
    } = terminator
    else {
        return here;
    };
    let OpKind::Binary { op, lhs, rhs } = &func.values[cond.0 as usize].kind else {
        return here;
    };
    // The refused string is immortal: an edge that proved a value is it
    // proves it holds nothing to give back, as a null holds nothing.
    let against_null = |one: ValueId, other: ValueId| {
        (matches!(
            func.values[other.0 as usize].kind,
            OpKind::ConstNull | OpKind::RefusedString
        ) && matches!(func.values[one.0 as usize].ty, HirType::Managed(_)))
        .then_some(one)
    };
    if let Some(subject) = against_null(*lhs, *rhs).or_else(|| against_null(*rhs, *lhs)) {
        let yes = then_target.0 as usize == to && else_target.0 as usize != to;
        let no = else_target.0 as usize == to && then_target.0 as usize != to;
        if (matches!(op, super::BinOp::Eq) && yes) || (matches!(op, super::BinOp::Ne) && no) {
            here.insert(subject);
        }
    }
    here
}

/// Values absent on entry to each block, carried forward.
///
/// `proves_null` answers it for one edge; a value it proved absent stays absent
/// through the block it lands in and out the other side, because SSA gives one
/// value one meaning. That is what lets a take survive a *join*: the arm that
/// tested the value and found nothing still says so two blocks later.
fn absent_on_entry(func: &Func) -> Vec<rustc_hash::FxHashSet<ValueId>> {
    let incoming = super::loops::predecessors(func);
    let mut known: Vec<rustc_hash::FxHashSet<ValueId>> =
        vec![rustc_hash::FxHashSet::default(); func.blocks.len()];
    // Index order, and a predecessor that has not been reached yet contributes
    // nothing -- which is the safe direction for a *must* fact and stops a back
    // edge from claiming anything.
    for at in 0..func.blocks.len() {
        let mut agreed: Option<rustc_hash::FxHashSet<ValueId>> = None;
        for (from, _) in &incoming[at] {
            let mut here = proves_null(func, *from, at);
            if (from.0 as usize) < at {
                here.extend(known[from.0 as usize].iter().copied());
            }
            agreed = Some(match agreed {
                None => here,
                Some(before) => before.intersection(&here).copied().collect(),
            });
        }
        known[at] = agreed.unwrap_or_default();
    }
    known
}

/// Whether every store in this function can be attributed to one object.
///
/// A store is aimed by naming something. If every `FieldSet` names an
/// allocation or a parameter directly, it hits exactly the object it names --
/// two allocations are two objects, and a parameter was bound before either
/// existed -- so the writes a pass records are all the writes there are.
///
/// A store through anything else could be aimed at a slot under another name,
/// and `loop-break` is why this is a *function-wide* question rather than a
/// per-store one: it writes `tail.next` where `tail` is a block parameter
/// carrying the head, so recording the write against `tail` leaves `head.next`
/// looking untouched. Believing that dropped the walk that gives the list back
/// and leaked all sixteen links.
fn stores_are_aimed(func: &Func, harmless: &rustc_hash::FxHashSet<String>) -> bool {
    func.blocks.iter().all(|block| {
        block.ops.iter().all(|value| {
            match &func.values[value.0 as usize].kind {
                OpKind::FieldSet { object, .. } => matches!(
                    func.values[object.0 as usize].kind,
                    OpKind::ObjectNew { .. } | OpKind::ArrayNew { .. } | OpKind::Param(_)
                ),
                OpKind::Call {
                    callee: super::Callee::Direct(name),
                    ..
                } => harmless.contains(name),
                // A global is reachable from inside any callee, and a call that
                // is not harmless can write through whatever it is handed.
                OpKind::GlobalSet { .. } | OpKind::Call { .. } => false,
                _ => true,
            }
        })
    })
}

/// Slots whose contents never need a count, and the values read out of them.
///
/// A frame object has no runtime destructor, so the counting pass emits by hand
/// the walk that gives its fields back. When a field holds *another* frame
/// object that walk is a load, a call and a branch to decide nothing -- the
/// storage of both ends with the frame whatever points at either.
///
/// `swap` is two such fields and `closure-capture` is one per iteration, and
/// together with `cycle` and `subclass-field` they were ninety operations, all
/// of them releases aimed at something that never reached the allocator.
///
/// # Why it has to be a fixpoint
///
/// `swap` stores `pair.b` into `pair.a` and back again, so what a slot holds is
/// a *load from another slot*, and neither can be settled before the other.
/// Assumed inert and contradicted, like every other safety property here: a
/// slot stops being inert when something is stored into it that is not a null,
/// not a frame object, and not a load from a slot that is still inert.
///
/// # What makes it sound
///
/// A store can only be aimed by naming something. If every `FieldSet` in the
/// function names an allocation or a parameter directly, a store hits exactly
/// the object it names -- two allocations are two objects, and a parameter was
/// bound before either existed -- so the stores recorded here are all the
/// stores there are. A store through a value that came out of a load could be
/// aimed anywhere, and gives up; so does a global, and so does a call that is
/// not `harmless`.
fn inert_slots(
    func: &Func,
    layouts: &[Layout],
    harmless: &rustc_hash::FxHashSet<String>,
) -> rustc_hash::FxHashSet<(ValueId, u32)> {
    let mut stored: rustc_hash::FxHashMap<(ValueId, u32), Vec<ValueId>> =
        rustc_hash::FxHashMap::default();
    for block in &func.blocks {
        for value in &block.ops {
            match &func.values[value.0 as usize].kind {
                OpKind::FieldSet {
                    object,
                    field,
                    value: put,
                    ..
                } => {
                    if !matches!(
                        func.values[object.0 as usize].kind,
                        OpKind::ObjectNew { .. } | OpKind::ArrayNew { .. } | OpKind::Param(_)
                    ) {
                        return rustc_hash::FxHashSet::default();
                    }
                    stored.entry((*object, *field)).or_default().push(*put);
                }
                // A runtime helper that cannot write an authored binding
                // writes no slot here either, whatever it is handed. The raise
                // helpers are the ones that asked: the error a raise hands to
                // `nts_raise` or `nts_uncaught` is an object, and every
                // concatenation past the string limit gained such a raise, so
                // `caught-message` gave up all of its slots again for an
                // error it never builds.
                OpKind::Call {
                    callee: super::Callee::External(name),
                    ..
                } if super::runtime::cannot_write_authored_bindings(name) => {}
                OpKind::Call {
                    callee: super::Callee::Direct(name),
                    ..
                } if harmless.contains(name) => {}
                // A callee can only write through what it is handed, so a call
                // handed nothing that can lead to an object cannot reach one.
                //
                // A string and a scalar are the whole of that: neither has a
                // reference field, so neither is a path to an allocation this
                // function made. The objects tracked here are `ObjectNew`s and
                // `ArrayNew`s of this function plus its parameters, and the
                // only way one of those reaches a callee is as an argument --
                // a store that put it somewhere else is a `FieldSet` recorded
                // above, and a global is `GlobalSet`, which still gives up.
                //
                // `caught-message` is what asked. Its `name` slot holds the
                // literal `"RangeError"` and nothing else, so the walk over the
                // dying error's fields loads an immortal word and releases it
                // -- seventeen times, once per call -- and the whole reason
                // that was not already elided is that the function also
                // concatenates two strings. Two string arguments, and the
                // blanket rule gave up the entire function for them.
                OpKind::Call { args, .. }
                    if args.iter().all(|argument| {
                        !leads_to_an_object(&func.values[argument.0 as usize].ty)
                    }) => {}
                OpKind::GlobalSet { .. } | OpKind::Call { .. } => {
                    return rustc_hash::FxHashSet::default();
                }
                _ => {}
            }
        }
    }

    // Every reference slot of every allocation, assumed inert.
    let mut inert: rustc_hash::FxHashSet<(ValueId, u32)> = rustc_hash::FxHashSet::default();
    for block in &func.blocks {
        for value in &block.ops {
            if matches!(
                func.values[value.0 as usize].kind,
                OpKind::ObjectNew { .. } | OpKind::ArrayNew { .. }
            ) {
                for field in reference_fields(func, layouts, *value) {
                    inert.insert((*value, field));
                }
            }
        }
    }

    loop {
        let mut doomed = Vec::new();
        for slot in &inert {
            let Some(puts) = stored.get(slot) else {
                continue;
            };
            if !puts.iter().all(|put| costs_nothing(func, &inert, *put)) {
                doomed.push(*slot);
            }
        }
        if doomed.is_empty() {
            return inert;
        }
        for slot in doomed {
            inert.remove(&slot);
        }
    }
}

/// Whether a value is one nothing has to give back.
///
/// A null, an object that lives in the frame, or a read of a slot that only
/// ever holds one of those.
/// Whether a value of this type can be a path to an object with fields.
///
/// Deliberately a short allow-list rather than a deny-list: a type this does
/// not recognise answers `true` and gives up, which is the direction a wrong
/// answer here has to fail in.
fn leads_to_an_object(ty: &HirType) -> bool {
    !matches!(
        ty,
        HirType::Int { .. }
            | HirType::Float { .. }
            | HirType::Bool
            | HirType::Void
            | HirType::Managed(super::ManagedType::String)
    )
}

fn costs_nothing(
    func: &Func,
    inert: &rustc_hash::FxHashSet<(ValueId, u32)>,
    value: ValueId,
) -> bool {
    match &func.values[value.0 as usize].kind {
        // The last three are the immortal constants, which [`counted_here`]
        // already answers `false` for and this used to answer `true` for -- two
        // lists deciding one question and disagreeing about three of its cases.
        //
        // A string literal is static data the runtime treats as immortal, a
        // named function used as a value is one object for the whole program,
        // and a frame-placed call result ends with the frame. None of the three
        // has anything to give back, so a slot that only ever holds them has
        // nothing to give back either.
        //
        // `constant-field` is what measures it: an object literal in a frame
        // holding one string literal, whose walk over the dying object's fields
        // loaded it and released it -- a load, a call and a branch an
        // iteration, to read an immortal word and return.
        OpKind::ConstNull
        | OpKind::RefusedString
        | OpKind::ConstUndefined
        | OpKind::ObjectNew { frame: true, .. }
        | OpKind::ConstString(_)
        | OpKind::ConstTemplate { .. }
        | OpKind::ClosureStatic
        | OpKind::Call { frame: Some(_), .. } => true,
        OpKind::FieldGet { object, field, .. } => inert.contains(&(*object, *field)),
        // An erased value is the same value in a wider representation, so what
        // it costs is what the thing inside costs. The list above already
        // answers `true` for a static closure and answered `false` for one
        // stored into an erased slot -- which is every optional callback field,
        // because `fn?: (x) => y` is `T | undefined` and that is erased.
        //
        // Fourth sighting of one shape: 0091 found erasure hiding frame-locality
        // from the reference counter, 0095 found it hiding ownership transfer,
        // `deleted-field` has 51 against 17 waiting on it, and this is it hiding
        // *immortality*. Each time the fact was already computed and the
        // erasure was between it and the pass that wanted it.
        OpKind::Erase { value, .. } => costs_nothing(func, inert, *value),
        _ => false,
    }
}

/// Stores that write over a zero, evaluated at the point each one stands.
///
/// [`Fresh::initializing_at`] answers this for one store while a block is being
/// rebuilt. This answers it for every store in the function up front, because
/// two other questions need it and neither is inside that loop.
///
/// The second question is the interesting one. A store over a zero *adds* an
/// edge and removes none, so it cannot disconnect anything from anything: no
/// borrow anywhere can be invalidated by it. That is what makes a list buildable
/// without counting -- `tail.next = made` writes a slot `freshness` has already
/// proved is null, so the chain from the head only ever grows.
fn initializing_stores(
    func: &Func,
    layouts: &[Layout],
    entering: &[Fresh],
    harmless: &rustc_hash::FxHashSet<String>,
    starts_zero: &rustc_hash::FxHashSet<u32>,
    returned: &slots::Returned,
    inputs: &slots::Inputs,
) -> (
    rustc_hash::FxHashSet<ValueId>,
    Vec<rustc_hash::FxHashSet<(ValueId, u32)>>,
) {
    let mut settled = rustc_hash::FxHashSet::default();
    let mut still_zero = vec![rustc_hash::FxHashSet::default(); func.blocks.len()];
    // `initializing` is safe without this: `Fresh` drops a base the moment it is
    // handed anywhere, so a store *through* a name it is tracking is one it saw.
    // Claiming a slot is still a zero at the end is the stronger statement, and
    // needs every write in the function to be attributable. See
    // `stores_are_aimed`.
    let attributable = stores_are_aimed(func, harmless);
    // A module's top-level statements, which run once and before anything else.
    // `let kept: Config | null = null` is a store over a global that is already
    // null -- the static initializer put it there -- and the release of what it
    // found was a counted operation in every program with a module-level
    // reference. Only the entry block, because that is the block this function
    // is known to reach first.
    let mut untouched: rustc_hash::FxHashSet<u32> = if func.name == super::lower::MODULE_INIT {
        starts_zero.clone()
    } else {
        rustc_hash::FxHashSet::default()
    };
    for (at, block) in func.blocks.iter().enumerate() {
        let mut fresh = entering.get(at).cloned().unwrap_or_default();
        for value in &block.ops {
            let kind = func.values[value.0 as usize].kind.clone();
            fresh.before(*value, inputs);
            if at == 0 && inputs.before(*value) {
                untouched.clear();
            }
            if matches!(kind, OpKind::FieldSet { .. } | OpKind::ArraySet { .. })
                && fresh.initializing_at(func, *value, inputs)
            {
                settled.insert(*value);
            }
            if at == 0 {
                match &kind {
                    OpKind::GlobalSet { global, .. } => {
                        if untouched.remove(global) {
                            settled.insert(*value);
                        }
                    }
                    // Anything a callee is handed can reach a global, and a
                    // body that is not here can reach one without being handed
                    // anything at all.
                    OpKind::Call {
                        callee: super::Callee::Direct(name),
                        ..
                    } if harmless.contains(name) => {}
                    OpKind::Call { .. } | OpKind::Retain(_) | OpKind::Release(_) => {
                        untouched.clear();
                    }
                    _ => {}
                }
            }
            if at == 0
                && (inputs.after(*value) || (inputs.cleanup(*value) && !settled.contains(value)))
            {
                untouched.clear();
            }
            fresh.observe(func, *value, &kind, harmless, returned, inputs);
        }
        fresh.end_block(inputs);
        // What is still a zero where the block ends, which is where a frame
        // object's fields are given back. A field the program cleared on its
        // way out holds nothing, and walking it is a load and a release to
        // decide that.
        if attributable {
            for base in &fresh.bases {
                for field in reference_fields(func, layouts, *base) {
                    if fresh.known_zero(*base, slots::Slot::Field(field)) {
                        still_zero[at].insert((*base, field));
                    }
                }
            }
        }
    }
    (settled, still_zero)
}

/// Owned values made once per call, which borrows can anchor to.
///
/// A value defined where [`CallRegions`] holds it names exactly one object for
/// the whole call -- which is what makes it safe to stretch its live range to
/// the exits and let borrows anchor to it. The entry block is the common case.
/// A block behind the entry's first branch is the same: the generic body
/// behind a `#whole` guard makes its frame cells there, and reading only the
/// entry block left every load out of such a cell unanchored. A value defined
/// in a loop names a different object each time round and cannot: one release
/// at one exit would give back one reference for however many objects the loop
/// made.
///
/// A value a `Return` hands back is here too. It is alive until the return, so
/// it anchors perfectly well; what it must *not* get is the live-range stretch,
/// because a value both returned and released at the same exit is consumed
/// twice. [`anchors`] is where that line is drawn, and drawing it here instead
/// cost `traversal` and `local-anchor` their whole walk -- both build a list in
/// a helper and hand back the head, so the one value the cursor could anchor to
/// was the one value excluded.
///
/// Excludes loads, which are borrow candidates and are anchored by `settled`
/// one step further up instead.
fn owned_for_the_call(
    func: &Func,
    layouts: &[Layout],
    regions: &mut CallRegions<'_>,
) -> rustc_hash::FxHashSet<ValueId> {
    let mut held = rustc_hash::FxHashSet::default();
    for (at, block) in func.blocks.iter().enumerate() {
        let entry = at == 0;
        for value in block.ops.iter().copied() {
            if counted(func, layouts, value)
                && !is_load(&func.values[value.0 as usize].kind)
                // A function parameter is an op in the entry block like any
                // other, and it is the one thing here that must never be
                // released: the caller holds it for the length of the call.
                // Sweeping them in meant every closure's `this` had its live
                // range stretched to the exits and a release emitted there, so
                // `aCellPerIteration` gave 4 where node gives 9 -- a cell freed
                // while it was still being written through.
                //
                // They need no help from this set: `anchored` recognises a
                // parameter by name, before it asks about `owned` at all.
                && !matches!(func.values[value.0 as usize].kind, OpKind::Param(_))
                && (entry || regions.value_held_through(value).is_some())
            {
                held.insert(value);
            }
        }
    }
    held
}

/// The owned values that borrows actually depend on, and so have to be kept.
///
/// Two ways to become one: being the container a settled load reads out of,
/// and being handed to a block parameter that settled. The second is the one
/// that matters for a walk -- the head of a list is passed into the loop and
/// never named again, so without this its reference dies on that edge and the
/// cursor would outlive it.
///
/// Only the ones that are used. Stretching every entry-block value to every
/// exit would delay frees nothing asked to delay and turn moves into copies.
fn anchors(
    func: &Func,
    crossing: &rustc_hash::FxHashSet<ValueId>,
    owned: &rustc_hash::FxHashSet<ValueId>,
) -> rustc_hash::FxHashSet<ValueId> {
    // A returned value is alive until the return without any help, and giving
    // it the stretch would have it released at the same exit that hands it
    // back: one reference, two consumers.
    let returned: rustc_hash::FxHashSet<ValueId> = func
        .blocks
        .iter()
        .filter_map(|block| match block.terminator {
            super::Terminator::Return(Some(value)) => Some(value),
            _ => None,
        })
        .collect();
    let mut kept = rustc_hash::FxHashSet::default();
    for &value in crossing {
        let container = match &func.values[value.0 as usize].kind {
            OpKind::FieldGet { object, .. } => Some(*object),
            OpKind::ArrayGet { array, .. } => Some(*array),
            _ => None,
        };
        if let Some(container) = container
            && owned.contains(&container)
            && !returned.contains(&container)
        {
            kept.insert(container);
        }
    }
    for block in &func.blocks {
        let carries = block.params.iter().any(|param| crossing.contains(param));
        if !carries {
            continue;
        }
        for other in &func.blocks {
            let args = match &other.terminator {
                super::Terminator::Jump { args, .. } => vec![args],
                super::Terminator::Branch {
                    then_args,
                    else_args,
                    ..
                } => vec![then_args, else_args],
                _ => Vec::new(),
            };
            for list in args {
                for (slot, arg) in list.iter().enumerate() {
                    if block
                        .params
                        .get(slot)
                        .is_some_and(|param| crossing.contains(param))
                        && owned.contains(arg)
                        && !returned.contains(arg)
                    {
                        kept.insert(*arg);
                    }
                }
            }
        }
    }
    kept
}

/// The borrows that outlive their own block, and the block parameters carrying
/// them.
///
/// A value reaches a later block by being passed as a block *argument*, so the
/// value read there is a different one. If every argument arriving at a
/// parameter is a borrow that needs no count, neither does the parameter --
/// and if any of them is not, the parameter is counted and the edges retain
/// for it as they always did.
///
/// # Which way the fixpoint runs
///
/// Downward. This starts by assuming every candidate *is* a borrow and removes
/// the ones evidence contradicts, and it terminates because the set only
/// shrinks.
///
/// It ran upward first -- assume nothing, add what can be proved -- and that is
/// wrong in a way no amount of seeding fixes. Borrowing is a safety property:
/// it says *nothing on any path kills the anchor*, and a property quantified
/// over all paths is a greatest fixpoint. Started from below, a loop-carried
/// borrow can never be established, because the only justification available is
/// circular: `at` is good if the load `at.next` is, and that load is good if
/// `at` is. Nothing enters that circle from outside it. The obligation to
/// *release*, by contrast, genuinely accumulates and genuinely is a least
/// fixpoint -- the two halves want opposite directions and shared one.
///
/// What keeps the optimism sound is the seed, not the loop. Only function
/// parameters, loads and block parameters are ever candidates. An allocation
/// and an owned call result are never in the set. A parameter that receives
/// one needs a separate lifetime anchor or an ownership transfer at its edge.
/// A load survives only while its container is anchored and the slot goes
/// on holding what it holds, which is a claim about stores and calls and is not
/// circular at all.
/// Call results that are stack-rooted handles handed back with no count: a
/// foreign call's +0 result, and a compiled function's that returns from the
/// stack (`Summaries::returns_from_the_stack`). Borrowed for their whole life
/// by the stack itself, so that a cursor walking siblings -- `n = next(n)`
/// round a loop -- is carried by its edges without a count, as a loaded
/// cursor is. Not one declared `Owned`, which arrives with a reference that
/// must be given back.
fn stack_borrowed_results<'a>(
    func: &'a Func,
    summaries: &'a Summaries,
) -> impl Iterator<Item = ValueId> + 'a {
    func.values
        .iter()
        .enumerate()
        .filter_map(move |(index, op)| {
            let value = ValueId(u32::try_from(index).ok()?);
            let handed_back = match &op.kind {
                OpKind::Call {
                    callee: super::Callee::Native(target),
                    ..
                } => !target.returns_owned,
                OpKind::Call {
                    callee: super::Callee::Direct(name),
                    ..
                } => summaries.stack_returns.contains(name),
                _ => false,
            };
            (handed_back && stack_rooted(func, value)).then_some(value)
        })
}

/// Whether `value` is a handle its host keeps alive on the native stack
/// (`native::Family::stack_rooted`): one that needs no count while it is in
/// the frame, whatever lets go of it elsewhere.
fn stack_rooted(func: &Func, value: ValueId) -> bool {
    func.values[value.0 as usize]
        .ty
        .counted_family()
        .is_some_and(super::native::Family::stack_rooted)
}

#[derive(Default)]
struct SlotOwnership {
    borrows: rustc_hash::FxHashSet<ValueId>,
    /// The stores that hand their previous reference to a load.
    take_pairs: rustc_hash::FxHashMap<ValueId, ValueId>,
}

fn slot_ownership(
    func: &Func,
    layouts: &[Layout],
    summaries: &Summaries,
    owned: &rustc_hash::FxHashSet<ValueId>,
    initializing: &rustc_hash::FxHashSet<ValueId>,
    owns: &rustc_hash::FxHashSet<ValueId>,
    live: &liveness::Liveness,
) -> SlotOwnership {
    if !eliding() {
        return SlotOwnership::default();
    }
    let (mut crossing, has_loads, has_block_params) = borrow_seeds(func, layouts, summaries, owns);
    // Nothing the fixpoint below would weigh: every candidate is a parameter
    // or a stack-rooted result, and stands as it is.
    if !has_loads && !has_block_params {
        return SlotOwnership {
            borrows: crossing,
            ..SlotOwnership::default()
        };
    }
    // Loads and block parameters in **one** fixpoint, not two, and running
    // down rather than up. In a loop they depend on each other circularly:
    // `at` is a block parameter carrying `head` and `at.next`, the load is good
    // only if `at` is, and `at` is good only if every argument arriving at it
    // is -- that load included. Asked from below the circle has no entrance;
    // asked from above it survives unless something outside it objects.
    let incoming = super::loops::predecessors(func);
    let (defined_in, reaches) = control_flow(func);
    let exposure = Exposure::of(func, layouts, summaries, live, initializing);
    let settle = |crossing: &mut rustc_hash::FxHashSet<ValueId>| {
        loop {
            let current = Standing {
                settled: crossing,
                owned,
                settled_globals: &summaries.settled_globals,
                defined_in: &defined_in,
                reaches: &reaches,
                exposure: &exposure,
            };
            let doomed = unproved_borrows(func, layouts, &current, &incoming, |_, _| {});
            if doomed.is_empty() {
                break;
            }
            for value in doomed {
                crossing.remove(&value);
            }
        }
    };
    // The full borrow proof comes first. Choosing a take as soon as its
    // overwrite is found can make that load's descendants buy references of
    // their own, even though all their reads precede the overwrite.
    settle(&mut crossing);
    let mut take_pairs = if has_loads {
        let around = Takes {
            live,
            exit: summaries.exit,
            settled_globals: &summaries.settled_globals,
            effects: &summaries.effects,
            harmless: &summaries.harmless,
            appends: None,
        };
        taking(func, layouts, &around)
    } else {
        rustc_hash::FxHashMap::default()
    };
    let takeable: rustc_hash::FxHashSet<_> = take_pairs.values().copied().collect();
    let edge_moves = last_use_edge_moves(func, layouts, summaries, live, &incoming, &crossing);
    // Choosing an edge move can remove a borrow that kept a different load
    // from taking its slot, and choosing a take can remove the last borrower
    // that held an edge argument. Only remove from the proven set. Decide
    // together, then revalidate before inspecting any surviving proof.
    loop {
        let moving = edge_moves.keys().any(|param| crossing.contains(param));
        let taking = takeable.iter().any(|value| crossing.contains(value));
        if !moving && !taking {
            break;
        }
        let current = Standing {
            settled: &crossing,
            owned,
            settled_globals: &summaries.settled_globals,
            defined_in: &defined_in,
            reaches: &reaches,
            exposure: &exposure,
        };
        let edge_held = if moving {
            edge_anchors(func, layouts, &current, &incoming, &edge_moves)
        } else {
            rustc_hash::FxHashSet::default()
        };
        let take_held = if taking {
            borrow_anchors(func, layouts, &current, &incoming, &takeable)
        } else {
            rustc_hash::FxHashSet::default()
        };
        let before = crossing.len();
        crossing.retain(|value| {
            (!takeable.contains(value) || take_held.contains(value))
                && edge_moves
                    .get(value)
                    .is_none_or(|arg| edge_held.contains(arg))
        });
        if crossing.len() == before {
            break;
        }
        settle(&mut crossing);
    }
    take_pairs.retain(|_, load| !crossing.contains(load));
    SlotOwnership {
        borrows: crossing,
        take_pairs,
    }
}

fn borrow_seeds(
    func: &Func,
    layouts: &[Layout],
    summaries: &Summaries,
    owns: &rustc_hash::FxHashSet<ValueId>,
) -> (rustc_hash::FxHashSet<ValueId>, bool, bool) {
    let mut crossing = rustc_hash::FxHashSet::default();
    // The seed is the soundness argument. A function parameter is borrowed by
    // this module's own convention -- never retained on entry, never released
    // on exit, because the caller holds it for the length of the call. A load
    // and a block parameter are *candidates*: they may turn out to be borrows,
    // and the loop below decides. Nothing else is ever in the set, which is
    // what stops an allocation or a call result from being assumed away.
    for (index, op) in func.values.iter().enumerate() {
        let value = ValueId(u32::try_from(index).unwrap_or(u32::MAX));
        if (matches!(op.kind, OpKind::Param(_)) || is_load(&op.kind))
            && counted(func, layouts, value)
            // Except a parameter this function *keeps*, which arrives owned
            // rather than borrowed and is handed on to the slot it is stored
            // into. See `consuming`.
            && !owns.contains(&value)
        {
            crossing.insert(value);
        }
    }
    let has_loads = crossing
        .iter()
        .any(|value| is_load(&func.values[value.0 as usize].kind));
    let before_params = crossing.len();
    crossing.extend(
        func.blocks
            .iter()
            .flat_map(|block| block.params.iter().copied())
            .filter(|param| counted(func, layouts, *param)),
    );
    let has_block_params = crossing.len() != before_params;
    crossing.extend(stack_borrowed_results(func, summaries));
    (crossing, has_loads, has_block_params)
}

/// One arrival can hand over its local reference when that name dies on the
/// edge. Whether the producer can also anchor a borrow has no bearing on the
/// ownership it already holds. The parameter can spend that reference just
/// as the source could, unless another use of the source still needs it.
fn last_use_edge_moves(
    func: &Func,
    layouts: &[Layout],
    summaries: &Summaries,
    live: &liveness::Liveness,
    incoming: &[Vec<(BlockId, Vec<ValueId>)>],
    crossing: &rustc_hash::FxHashSet<ValueId>,
) -> rustc_hash::FxHashMap<ValueId, ValueId> {
    let transfers = Transfers {
        func,
        layouts,
        live,
    };
    let mut moves = rustc_hash::FxHashMap::default();
    for (index, block) in func.blocks.iter().enumerate() {
        let [(source, args)] = incoming[index].as_slice() else {
            continue;
        };
        let target = BlockId(u32::try_from(index).unwrap_or(u32::MAX));
        if *source == target || !block.params.iter().any(|param| crossing.contains(param)) {
            continue;
        }
        let mut once = rustc_hash::FxHashSet::default();
        let mut repeated = rustc_hash::FxHashSet::default();
        for &arg in args {
            if !once.insert(arg) {
                repeated.insert(arg);
            }
        }
        for (&param, &arg) in block.params.iter().zip(args) {
            let demanded = crossing.contains(&param) && !repeated.contains(&arg);
            if transfers.can_move(
                arg,
                arrives_owned(&func.value(arg).kind, summaries),
                demanded,
                AfterUse::Edge {
                    from: *source,
                    to: target,
                },
            ) {
                moves.insert(param, arg);
            }
        }
    }
    if !moves.is_empty() {
        for block in &func.blocks {
            for id in &block.ops {
                if let OpKind::Await {
                    rejects_to: Some(ref rejection),
                    ..
                } = func.value(*id).kind
                {
                    for param in &func.blocks[rejection.handler.0 as usize].params {
                        moves.remove(param);
                    }
                }
            }
        }
    }
    moves
}

struct Transfers<'a> {
    func: &'a Func,
    layouts: &'a [Layout],
    live: &'a liveness::Liveness,
}

#[derive(Clone, Copy)]
enum AfterUse<'a> {
    Edge {
        from: BlockId,
        to: BlockId,
    },
    Op {
        block: BlockId,
        position: usize,
        reads: &'a LastReads,
    },
}

impl Transfers<'_> {
    /// An owning continuation can take the local's reference when that name
    /// has no use left there. The continuation is an edge or the code after
    /// a representation change. A frame keeps the duty to give up its fields.
    fn can_move(
        &self,
        source: ValueId,
        held: bool,
        demanded: bool,
        afterwards: AfterUse<'_>,
    ) -> bool {
        if !held || !demanded {
            return false;
        }
        let dead = match afterwards {
            AfterUse::Edge { from, to } => {
                self.live.available(from).contains(&source)
                    && !self.live.live_in(to).contains(&source)
            }
            AfterUse::Op {
                block,
                position,
                reads,
            } => self.live.dies_in(block, source) && !reads.read_after(position, source),
        };
        let op = self.func.value(source);
        dead && op.ty.counting().is_none()
            && !matches!(op.kind, OpKind::ObjectNew { frame: true, .. })
            && counted(self.func, self.layouts, source)
    }
}

fn renamed_from(kind: &OpKind) -> Option<ValueId> {
    match kind {
        OpKind::Erase { value, .. } | OpKind::Unerase { value, .. } => Some(*value),
        _ => None,
    }
}

/// The ordinary borrow proof has already run. Its copies and the operations
/// that take ownership tell us which representation names need a reference.
/// A chain can carry the original reference through those names rather than
/// buy the last one anew. Counting's repackaging move already implements the
/// handoff when the source dies.
fn prefer_rename_moves(
    transfers: &Transfers<'_>,
    hands_over: &rustc_hash::FxHashMap<ValueId, Vec<ValueId>>,
    returns_owned: bool,
    of: &mut [Ownership],
) {
    let func = transfers.func;
    for (index, block) in func.blocks.iter().enumerate() {
        if !block
            .ops
            .iter()
            .any(|id| of[id.0 as usize] == Ownership::Borrowed && repackages(&func.value(*id).kind))
        {
            continue;
        }
        let (demanded, first_store) = rename_demand(func, block, hands_over, returns_owned, of);
        if demanded.is_empty() {
            continue;
        }
        let reads = LastReads::of(func, &block.ops, &block.terminator);
        let block_id = BlockId(u32::try_from(index).unwrap_or(u32::MAX));
        for (position, &id) in block.ops.iter().enumerate() {
            if of[id.0 as usize] == Ownership::Borrowed
                && let Some(source) = renamed_from(&func.value(id).kind)
                // A store may already have handed this reference to its slot
                // while leaving later reads alive. The slot now holds it.
                && first_store.get(&source).is_none_or(|&store| store > position)
                && transfers.can_move(
                    source,
                    matches!(of[source.0 as usize], Ownership::Produced | Ownership::Copied | Ownership::Taken),
                    demanded.contains(&id),
                    AfterUse::Op { block: block_id, position, reads: &reads },
                )
            {
                of[id.0 as usize] = Ownership::Copied;
            }
        }
    }
}

fn rename_demand(
    func: &Func,
    block: &super::Block,
    hands_over: &rustc_hash::FxHashMap<ValueId, Vec<ValueId>>,
    returns_owned: bool,
    of: &[Ownership],
) -> (
    rustc_hash::FxHashSet<ValueId>,
    rustc_hash::FxHashMap<ValueId, usize>,
) {
    let mut demanded = rustc_hash::FxHashSet::default();
    let mut first_store = rustc_hash::FxHashMap::default();
    let mut read_once = rustc_hash::FxHashSet::default();
    let mut read_again = rustc_hash::FxHashSet::default();
    let mut read = |value| {
        if repackages(&func.value(value).kind) && !read_once.insert(value) {
            read_again.insert(value);
        }
    };
    for (position, &id) in block.ops.iter().enumerate() {
        let kind = &func.value(id).kind;
        if of[id.0 as usize] == Ownership::Copied && repackages(kind) {
            demanded.insert(id);
        }
        if let OpKind::FieldSet { value, .. }
        | OpKind::ArraySet { value, .. }
        | OpKind::GlobalSet { value, .. } = kind
        {
            demanded.insert(*value);
            first_store.entry(*value).or_insert(position);
        }
        demanded.extend(hands_over.get(&id).into_iter().flatten().copied());
        super::verify::reads(kind).each(&mut read);
    }
    for value in super::operands_of_terminator(&block.terminator) {
        read(value);
    }
    let mut edge = |target: BlockId, args: &[ValueId]| {
        for (&arg, &param) in args.iter().zip(&func.blocks[target.0 as usize].params) {
            if of[param.0 as usize] == Ownership::Produced {
                demanded.insert(arg);
            }
        }
    };
    match &block.terminator {
        super::Terminator::Jump { target, args } => edge(*target, args),
        super::Terminator::Branch {
            then_target,
            then_args,
            else_target,
            else_args,
            ..
        } => {
            edge(*then_target, then_args);
            edge(*else_target, else_args);
        }
        super::Terminator::Return(Some(value)) if returns_owned => {
            demanded.insert(*value);
        }
        _ => {}
    }
    // Visit each rename after its users. A second reader of an intermediate
    // name keeps the borrow and the consumers keep their original counts.
    for &id in block.ops.iter().rev() {
        if demanded.contains(&id)
            && let Some(source) = renamed_from(&func.value(id).kind)
            && !read_again.contains(&source)
        {
            demanded.insert(source);
        }
    }
    (demanded, first_store)
}

/// Ignore the arrival itself when asking what still holds its source. Both
/// direct and transitive borrows must keep their witness. A root used by both
/// mutually exclusive transfer edges needs no extra reference.
fn edge_anchors(
    func: &Func,
    layouts: &[Layout],
    standing: &Standing<'_>,
    incoming: &[Vec<(BlockId, Vec<ValueId>)>],
    moves: &rustc_hash::FxHashMap<ValueId, ValueId>,
) -> rustc_hash::FxHashSet<ValueId> {
    let mut kept = rustc_hash::FxHashSet::default();
    let unproved = unproved_borrows(func, layouts, standing, incoming, |borrow, anchor| {
        if moves.get(&borrow) != Some(&anchor) {
            kept.insert(anchor);
        }
    });
    debug_assert_eq!(unproved, []);
    kept
}

/// Keep every borrow with no take of its own and every anchor it depends on.
/// The walk closes over dependencies between competing takes, so a chain of
/// takes reachable only from one another can all take in the same decision.
/// Removing the other borrows only shortens exposure windows. Each kept
/// borrow still has every anchor used to prove it, and examining all loads
/// during pairing means rejecting a pair cannot expose an earlier load.
fn borrow_anchors(
    func: &Func,
    layouts: &[Layout],
    standing: &Standing<'_>,
    incoming: &[Vec<(BlockId, Vec<ValueId>)>],
    takeable: &rustc_hash::FxHashSet<ValueId>,
) -> rustc_hash::FxHashSet<ValueId> {
    let mut needed = Vec::new();
    let mut dependencies: rustc_hash::FxHashMap<ValueId, Vec<ValueId>> =
        rustc_hash::FxHashMap::default();
    let unproved = unproved_borrows(func, layouts, standing, incoming, |borrow, anchor| {
        if takeable.contains(&anchor) && standing.settled.contains(&anchor) {
            if takeable.contains(&borrow) {
                dependencies.entry(borrow).or_default().push(anchor);
            } else {
                needed.push(anchor);
            }
        }
    });
    debug_assert_eq!(unproved, []);
    let mut kept = rustc_hash::FxHashSet::default();
    while let Some(anchor) = needed.pop() {
        if kept.insert(anchor) {
            needed.extend(dependencies.remove(&anchor).into_iter().flatten());
        }
    }
    kept
}

fn unproved_borrows(
    func: &Func,
    layouts: &[Layout],
    standing: &Standing<'_>,
    incoming: &[Vec<(BlockId, Vec<ValueId>)>],
    mut depends_on: impl FnMut(ValueId, ValueId),
) -> Vec<ValueId> {
    let crossing = standing.settled;
    let exposure = standing.exposure;
    let mut doomed = Vec::new();
    for &value in crossing {
        let kind = &func.values[value.0 as usize].kind;
        // A stack-rooted handle needs no anchor: the stack is one.
        if !is_load(kind) || stack_rooted(func, value) {
            continue;
        }
        let (container, field) = match kind {
            OpKind::FieldGet { object, field, .. } => (*object, Some(*field)),
            OpKind::ArrayGet { array, .. } => (*array, None),
            // A settled global is: nothing can write it while a load of it
            // is held (`settled_globals`), so the load needs no anchor.
            OpKind::GlobalGet(global) if standing.settled_globals.contains(global) => {
                continue;
            }
            // Any other global is a slot with nothing to anchor to -- no
            // container whose life it shares -- so it is never borrowed for
            // a whole function. Block by block it still is, where
            // `borrows_safely` can see that nothing in between writes it,
            // and that is how `global-array` reaches zero.
            _ => {
                doomed.push(value);
                continue;
            }
        };
        if !anchored(func, standing, container)
            || !slot_survives(
                func,
                layouts,
                standing,
                container,
                field,
                value,
                &exposure.resting_on(crossing, value),
            )
        {
            doomed.push(value);
        } else {
            depends_on(value, container);
        }
    }
    for (at, block) in func.blocks.iter().enumerate() {
        let arriving = &incoming[at];
        if arriving.is_empty() {
            continue;
        }
        for (slot, param) in block.params.iter().enumerate() {
            // An argument that is an owned anchor is as good as a
            // borrow: the frame is holding it and this pass keeps it held.
            // Without that, a walk over a list the function built loses its
            // cursor on the entry edge -- the head is an allocation, not a
            // borrow, and every step after it is counted.
            //
            // And one that has been *put inside* something anchored is as
            // good again. That is the link a list has just been extended
            // with: stored into `tail.next` before it is carried round, so
            // the list is already holding it by the time the edge takes it,
            // and the retain the edge was doing was for a reference the
            // list had.
            if crossing.contains(param)
                    && !arriving.iter().all(|(_, args)| {
                        args.get(slot).is_some_and(|arg| {
                            let anchor = if crossing.contains(arg)
                                || standing.owned.contains(arg)
                                // A null carries no count, so it is no reason
                                // for a stack-rooted parameter to keep one:
                                // `d === null ? null : query(d)`.
                                || (stack_rooted(func, *param)
                                    && matches!(func.values[arg.0 as usize].kind, OpKind::ConstNull))
                            {
                                Some(*arg)
                            } else {
                                housed_anchor(func, layouts, standing, *arg)
                            };
                            anchor.is_some_and(|anchor| {
                                depends_on(*param, anchor);
                                true
                            })
                        })
                    })
                {
                    doomed.push(*param);
                }
        }
    }
    doomed
}

/// What a block-local borrow decision needs about the rest of the function.
///
/// Two facts, read together because they are always wanted together: where
/// values are live, and which functions can overwrite a slot.
struct Surroundings<'a> {
    live: &'a liveness::Liveness,
    mutates: &'a rustc_hash::FxHashSet<String>,
    /// The same question for a dispatch, which has no single callee.
    mutating_slots: &'a rustc_hash::FxHashSet<u32>,
    /// Whether a release can run foreign code ([`Summaries::foreign_counts`]).
    foreign_counts: bool,
    exit: Exit,
    /// The globals whose one write ends no borrow ([`settled_globals`]).
    settled_globals: &'a rustc_hash::FxHashSet<u32>,
}

/// The operations `func`'s blocks hold: what it does, where its value arena
/// also keeps what a pass made unreachable.
fn held_ops(func: &Func) -> impl Iterator<Item = &OpKind> {
    func.blocks
        .iter()
        .flat_map(|block| &block.ops)
        .map(|value| &func.values[value.0 as usize].kind)
}

/// Whether `object` is an object or array its own function allocates.
pub(super) fn allocated_here(func: &Func, object: ValueId) -> bool {
    matches!(
        func.values[object.0 as usize].kind,
        OpKind::ObjectNew { .. } | OpKind::ArrayNew { .. }
    )
}

/// The functions, and the dispatch slots, whose call can overwrite a slot a
/// caller's borrow was read from: by a store of their own, or by calling one
/// that can.
///
/// What a function does is the operations its blocks hold. Its value arena
/// also keeps what a pass made unreachable: a `#into` variant is its original
/// with each refusal sent to a null return, and the original's error object,
/// built for the throw, is still there, stores and all.
///
/// A store into an object this activation allocated overwrites no such slot:
/// the object did not exist when the caller read the borrow. That is the
/// error a throw builds before it leaves (`RangeError`'s message and name).
fn mutating(
    program: &Program,
    exit: Exit,
    foreign_counts: bool,
) -> (rustc_hash::FxHashSet<String>, rustc_hash::FxHashSet<u32>) {
    let mut slots: rustc_hash::FxHashSet<u32> = rustc_hash::FxHashSet::default();
    let mut mutates: rustc_hash::FxHashSet<String> = program
        .funcs
        .iter()
        .filter(|func| {
            held_ops(func).any(|kind| match kind {
                OpKind::FieldSet { object, .. } | OpKind::ArraySet { array: object, .. } => {
                    !allocated_here(func, *object)
                }
                OpKind::GlobalSet { .. } => true,
                _ => false,
            })
        })
        .map(|func| func.name.clone())
        .collect();

    loop {
        let mut grew = false;
        for func in &program.funcs {
            if mutates.contains(&func.name) {
                continue;
            }
            let reaches = held_ops(func).any(|kind| match kind {
                OpKind::Call {
                    callee: super::Callee::Direct(name),
                    ..
                } => mutates.contains(name),
                // A dispatch reaches a store when some implementation in the
                // slot does, which is the same question asked of a set. Before
                // this it was `true` unconditionally, and the cost was not the
                // dispatch itself: a *direct* call to a method that merely
                // contains one inherited the answer through this fixpoint. So
                // `Shape#describe`, which stores nothing and calls
                // `this.area()`, counted as mutating -- and every borrow across
                // a call to it became a retain and a release.
                OpKind::Call {
                    callee: super::Callee::Virtual { slot, .. },
                    ..
                } => slots.contains(slot),
                // A helper the runtime marks `NTS_READS_ONLY` stores nothing,
                // which is the whole of what a borrow needs to survive it. The
                // comment above `mutating` named this as the coarse case and
                // said where the fact should live; `hir::runtime` carries it
                // now, checked against the header. So does one whose only
                // effect is retaining what it returns (`stores_nothing`).
                OpKind::Call {
                    callee: super::Callee::External(name),
                    ..
                } => {
                    !exit.terminates(kind)
                        && !super::runtime::leaves_slots_untouched(name, foreign_counts)
                }
                OpKind::Call { .. } => true,
                _ => false,
            });
            if reaches {
                mutates.insert(func.name.clone());
                grew = true;
            }
        }
        // The slots, from the functions, in the same round. A slot that gains an
        // implementation this round makes its callers mutating in the next one,
        // which is why the two cannot be computed one after the other.
        for layout in &program.layouts {
            for (&slot, method) in &layout.methods {
                if mutates.contains(method) && slots.insert(slot) {
                    grew = true;
                }
            }
        }
        if !grew {
            return (mutates, slots);
        }
    }
}

/// Whether a value needs counting at all.
///
pub(super) fn counted(func: &Func, layouts: &[Layout], value: ValueId) -> bool {
    counted_from(func, layouts, value, &mut rustc_hash::FxHashSet::default())
}

/// The arguments every edge into a block carries, for one parameter slot.
fn arriving_on(func: &Func, block: usize, slot: usize) -> Option<Vec<ValueId>> {
    let mut arriving = Vec::new();
    for source in &func.blocks {
        let edges: Vec<(BlockId, &Vec<ValueId>)> = match &source.terminator {
            super::Terminator::Jump { target, args } => vec![(*target, args)],
            super::Terminator::Branch {
                then_target,
                then_args,
                else_target,
                else_args,
                ..
            } => vec![(*then_target, then_args), (*else_target, else_args)],
            _ => Vec::new(),
        };
        for (target, args) in edges {
            if target.0 as usize == block {
                // An edge that carries too few arguments is one this cannot
                // read, and a fact it cannot read is one it does not claim.
                arriving.push(*args.get(slot)?);
            }
        }
    }
    Some(arriving)
}

fn counted_from(
    func: &Func,
    layouts: &[Layout],
    mut value: ValueId,
    seen: &mut rustc_hash::FxHashSet<ValueId>,
) -> bool {
    loop {
        let op = func.value(value);
        if !op.ty.is_counted() {
            return false;
        }
        // Erase and Unerase both carry the original pointer. A name of a
        // frame object never performs its field walk. The frame itself owns
        // that teardown, and liveness follows every name through the reads
        // that keep its fields alive.
        if let Some(inner) = renamed_from(&op.kind) {
            if matches!(
                func.value(inner).kind,
                OpKind::ObjectNew { frame: true, .. }
            ) {
                return false;
            }
            value = inner;
            continue;
        }
        // A block parameter costs what its arriving arguments cost. Passing
        // a null or a frame object through a parameter adds no reference.
        // Revisiting a parameter contributes nothing; a different arrival
        // can still establish that the parameter holds a counted value.
        let OpKind::BlockParam(slot) = op.kind else {
            return counted_here(func, layouts, value);
        };
        if !seen.insert(value) {
            return false;
        }
        let Some(block) = func
            .blocks
            .iter()
            .position(|block| block.params.get(slot as usize) == Some(&value))
        else {
            return true;
        };
        let Some(arriving) = arriving_on(func, block, slot as usize) else {
            return true;
        };
        return arriving
            .into_iter()
            .any(|argument| counted_from(func, layouts, argument, seen));
    }
}

fn counted_here(func: &Func, layouts: &[Layout], value: ValueId) -> bool {
    let op = &func.values[value.0 as usize];
    match op.kind {
        // A constant with no count to change.
        //
        // A string is static data the runtime treats as immortal. A null is not
        // an object at all: `nts_retain` and `nts_release` both return
        // immediately for one, so counting it was never *wrong* -- it was an
        // out-of-line call per occurrence to decide nothing, and every
        // `x !== null` inside a loop has one.
        //
        // `List#isShorterThan` is the whole argument for the second: a
        // five-line loop that spent four of its six retains and four of its ten
        // releases on a constant the compiler had just written two lines above
        // as `(NtsObj_Element *)0`.
        // A named function used as a value is one object for the whole program:
        // the C backend emits it `static ... = {{&desc, NTS_IMMORTAL, 0, 0}}`
        // rather than allocating it, and the runtime reads that word and stops.
        // So it was already never counted at *run* time; this stops paying the
        // call to find out.
        // A string built into the caller's frame belongs here too, and for the
        // reason above it: `place_allocations` gives a call that storage only
        // where the result does not outlive the frame, `nts_str_place` marks it
        // `NTS_IMMORTAL`, and a string holds no references. Seventeen of these
        // were counted in `string-build` -- one release an iteration, for
        // storage that was never allocated.
        OpKind::ConstString(_)
        | OpKind::ConstTemplate { .. }
        | OpKind::ConstNull
        | OpKind::RefusedString
        | OpKind::ConstUndefined
        | OpKind::ClosureStatic
        | OpKind::Call { frame: Some(_), .. } => false,

        // A frame object has no count of its own -- it goes away when the frame
        // does, and counting it would at best be wasted work and at worst call
        // `free` on a stack address. But it still *ends*, and if it holds
        // references they have to be given up then. So it is tracked exactly
        // like anything else, and only the release differs.
        OpKind::ObjectNew { frame: true, .. } => !reference_fields(func, layouts, value).is_empty(),
        _ => true,
    }
}

/// Whether this function holds a reference of its own to a value.
///
/// Everything counted is owned except a parameter, which the caller holds for
/// the length of the call. An owned value is retained where it is produced and
/// released where it dies; a borrowed one is neither.
pub(super) fn owned(func: &Func, layouts: &[Layout], value: ValueId) -> bool {
    counted(func, layouts, value) && !matches!(func.values[value.0 as usize].kind, OpKind::Param(_))
}

/// Whether a producer already yields a reference the function owns.
pub(super) fn produces_owned(kind: &OpKind) -> bool {
    matches!(
        kind,
        OpKind::ObjectNew { .. }
            | OpKind::ArrayNew { .. }
            | OpKind::Call { .. }
            | OpKind::Binary {
                op: super::BinOp::Concat,
                ..
            }
            // A block parameter arrives from an edge, and the edge retained for
            // it. Retaining again here would count one reference twice.
            | OpKind::BlockParam(_)
            | OpKind::ConcatParts(_)
    )
}

/// Whether a value arrives holding a reference of its own, whatever it was
/// computed from: an allocation, a concatenation, or a call whose result is
/// +1 -- every call but one that hands back an argument
/// (`Summaries::hands_back`), one that returns a handle from the stack
/// (`Summaries::stack_returns`), and a foreign function's +0 result.
///
/// [`classify`] makes these `Produced`, and [`Exposure::resting_on`] leaves
/// them out of what a borrow has to outlive: a value holding its own
/// reference no longer needs the slot it was computed from. One rule, read by
/// both, so a value one of them calls owned the other cannot call borrowed.
fn arrives_owned(kind: &OpKind, summaries: &Summaries) -> bool {
    match kind {
        OpKind::Call {
            callee: super::Callee::Direct(name) | super::Callee::External(name),
            ..
        } => !summaries.stack_returns.contains(name) && !summaries.hands_back.contains(name),
        OpKind::Call {
            callee: super::Callee::Native(target),
            ..
        } => target.returns_owned,
        // A block parameter's reference is its edges' question, and
        // `slot_ownership` answers it.
        OpKind::BlockParam(_) => false,
        other => produces_owned(other),
    }
}

/// Whether to elide at all.
///
/// `NTS_RC_NAIVE=1` turns every elision off and emits the counting a
/// correctness-first implementation would. Nothing else changes: the program
/// still runs and still agrees with node, it simply pays for every reference.
///
/// That is the denominator `tooling/memory` divides by. A count on its own says
/// nothing -- `awfy-bounce` has five reference-counting operations and is one of
/// the worst rows in the table, while `awfy-list` had thirty-eight and is among
/// the best. What says whether the elision is good is the *ratio*, which is what
/// Lobster means when it reports eliminating 95% of them.
pub(super) fn eliding() -> bool {
    std::env::var_os("NTS_RC_NAIVE").is_none()
}

/// Whether nothing in this function can invalidate a borrow.
///
/// A reference read out of a slot belongs to that slot, and stays good while
/// the slot still holds it and the container still exists. What can break that
/// is a store, a call that might store, or a release. A function containing
/// none of them breaks neither, for its whole body rather than for a stretch of
/// one block -- which is the difference that matters, because the shape this
/// exists for carries its value across a loop's back edge.
///
/// Allocation is excluded too, and not because it invalidates anything: an
/// allocated object is *owned*, and owning one thing means the function has
/// counting to do after all. Excluding it is what makes the answer here "count
/// nothing" rather than "count almost nothing".
///
/// `List#isShorterThan` is the shape: `xTail = xTail.next` in a loop, no store
/// and no call anywhere in it, and sixteen reference-counting operations in a
/// five-line body. Every one of them is unnecessary, and `borrows_safely`
/// cannot say so because it reasons one block at a time.
pub(super) fn inert(func: &Func) -> bool {
    eliding() && func.values.iter().all(|op| quiet(&op.kind))
}

/// Whether one operation can store, call, allocate or suspend.
///
/// The per-operation half of [`inert`], which asks it of a whole function.
/// Extracted because [`taking`] needs the same question of one operation at a
/// time: anything that can run other code can reach any slot.
fn quiet(kind: &OpKind) -> bool {
    match kind {
        OpKind::Param(_)
        | OpKind::Optional { .. }
        | OpKind::OptionalDefined(_)
        | OpKind::OptionalPayload(_)
        | OpKind::BlockParam(_)
        | OpKind::ConstInt(_)
        | OpKind::ConstHandle(_)
        | OpKind::ConstFloat(_)
        | OpKind::DispatchSlot(_)
        | OpKind::OwnFrame
        | OpKind::ConstBool(_)
        | OpKind::ConstString(_)
        | OpKind::ConstTemplate { .. }
        | OpKind::ConstNull
        | OpKind::RefusedString
        | OpKind::ConstUndefined
        | OpKind::ClosureStatic
        | OpKind::TagOf { .. }
        | OpKind::Unerase { .. }
        | OpKind::Unary { .. }
        | OpKind::Convert(_)
        | OpKind::NativePointerBits { .. }
        | OpKind::NativeStringView { .. }
        | OpKind::FieldView { .. }
        | OpKind::Length(_)
        | OpKind::FieldGet { .. }
        | OpKind::ArrayGet { .. }
        | OpKind::GlobalGet(_)
        | OpKind::StringUnitAt { .. }
        | OpKind::KeyIndex { .. }
        | OpKind::StringFragment { .. } => true,
        // Concatenation allocates. Every other binary is arithmetic or a
        // comparison.
        OpKind::Binary { op, .. } => !matches!(op, super::BinOp::Concat),
        // A helper the runtime marks `NTS_READS_ONLY` is a call and is none of
        // the four things this asks about: it reads through its arguments and
        // returns. `Stat.accessed` reads `this.atime` and hands it to
        // `nts_date_value`, which loads a double -- and that call alone made
        // the whole function not inert, so the borrow became a retain and a
        // release. 34 of `tests/memory/dates`' 51 operations.
        OpKind::Call {
            callee: super::Callee::External(name),
            ..
        } => super::runtime::reads_only(name) || super::runtime::records_string_facts(name),
        // Everything else stores, calls, allocates, or suspends. `Erase` is
        // here for being a boxing operation rather than for being unsafe.
        _ => false,
    }
}

/// Callees that leave an object exactly as fresh as it arrived.
///
/// The first column of the per-function summary record 0024 asks for, in its
/// narrowest useful form: a function that writes no reference into any slot,
/// hands the object to nobody, and returns nothing. Every constructor generated
/// for a class whose fields are numbers and nullable references is one.
///
/// It matters because `Fresh` stops tracking an object the moment it is handed
/// to a call, and a constructor is the one call that certainly *only*
/// initializes. So the first real store to a field loaded the slot and released
/// what it found -- which is the null the constructor had just put there. One
/// wasted call per field per object, in every program that allocates: thirty
/// two of `traversal`'s ninety nine, and every operation `store-elsewhere` had
/// left above its floor.
///
/// Transitive, because a constructor calls its base's constructor. `super(t)`
/// is a call, and refusing every function that contains one left every derived
/// class outside the set -- so the first store to a field of a `Derived` loaded
/// the slot and released the null `Base` had written into it. A call to a
/// function that is itself in the set can do nothing this one could not.
///
/// A least fixpoint, so a recursive constructor never qualifies. That is the
/// safe direction and costs nothing real: a constructor that calls itself is
/// not the shape this exists for.
fn initializing_only(
    program: &Program,
    layouts: &[Layout],
    inputs: &rustc_hash::FxHashMap<String, slots::Inputs>,
) -> rustc_hash::FxHashSet<String> {
    fn qualifies(
        func: &Func,
        layouts: &[Layout],
        harmless: &rustc_hash::FxHashSet<String>,
        inputs: &slots::Inputs,
    ) -> bool {
        // Returning a *number* hands out no reference, so it says nothing about
        // what the function did to what it was given. Refusing it left every
        // accessor and every closure body outside the set -- `Closure0__call`
        // reads one field and returns a double, and its being excluded was the
        // whole of `closure-capture`'s seventeen operations.
        !inputs.reenters()
            && func.blocks.iter().all(|block| match block.terminator {
                super::Terminator::Return(Some(value)) => !counted(func, layouts, value),
                _ => true,
            })
            && func.values.iter().all(|op| match &op.kind {
                OpKind::FieldSet { value: stored, .. } | OpKind::ArraySet { value: stored, .. } => {
                    !counted(func, layouts, *stored)
                }
                OpKind::GlobalSet { .. } => false,
                OpKind::Call {
                    callee: super::Callee::Direct(name),
                    ..
                } => harmless.contains(name),
                other => quiet(other),
            })
    }

    let mut harmless = rustc_hash::FxHashSet::default();
    loop {
        let mut grew = false;
        for func in &program.funcs {
            if !harmless.contains(&func.name)
                && qualifies(func, layouts, &harmless, &inputs[&func.name])
            {
                harmless.insert(func.name.clone());
                grew = true;
            }
        }
        if !grew {
            return harmless;
        }
    }
}

/// Runtime helpers that take ownership of an argument, and which one.
///
/// The `consumes` column of record 0024's per-function summary, for the
/// functions that have no HIR to read it off. `push` puts the reference in the
/// element slot and the array gives it back when it is dropped, so the caller
/// has nothing left to give up: the birth reference moves in.
///
/// It used to retain what it was given while the caller released its own a
/// moment later -- two operations to move a reference one slot, on every
/// element of every array of objects a program builds.
///
/// There is exactly one emitter, `lower_pushes`, and the runtime's own comment
/// states the convention, so the two cannot drift silently. `unshift` is the
/// same operation at the other end and joins it here for the same reason.
///
/// **`nts_array_push_value` too**, which its header has always called
/// "consuming, like `nts_array_push_ref`" and which stores without a retain.
/// Missing from here, the caller released the reference the array had just
/// taken: twenty pushes of one object into an `unknown[]` left its count
/// where it was, and truncating the array freed it while another array still
/// held it -- invisible to valgrind for a managed object, whose freed memory
/// the runtime pools, and a `g_object_unref` of a freed `GObject` for a handle.
///
/// **The appends that write a number, a unit or a slice** (`nts_str_append_number`
/// and its siblings) take their left side as `nts_str_append` does: in place
/// where the count is one, else a grown copy with the old one given back. They
/// are made before counting (`hir::destinations`), so the move is decided
/// here, where `nts_str_append`'s is decided in `rc`'s concatenation arm.
///
/// **`nts_raise` and a resuming `nts_uncaught` too**, their thrown argument. The runtime
/// takes the caller's reference, uncounted: either `nts_raise_take` hands it to
/// a handler or a landing hands it to the host wrapper. Missing from here,
/// the raising copy of a method released
/// what it had just thrown: the object died while the slot still named it, and
/// the handler read freed memory -- `throw new Oops(v)` inside `check.call(..)`
/// in a `try`, a use after free under the address sanitizer on main and invisible
/// without it, because the runtime pools freed objects (the JVM lane's
/// raise-oops, 2026-10-14).
const RUNTIME_CONSUMES: &[(&str, usize)] = &[
    ("nts_array_push_ref", 1),
    ("nts_array_unshift_ref", 1),
    ("nts_array_push_value", 1),
    ("nts_array_unshift_value", 1),
    ("nts_array_push_ref_in", 2),
    ("nts_array_push_value_in", 2),
    ("nts_raise", 0),
    ("nts_uncaught", 0),
    ("nts_str_append_at", 0),
    ("nts_str_append_char_at", 0),
    ("nts_str_append_char_code", 0),
    ("nts_str_append_json_quoted", 0),
    ("nts_str_append_number", 0),
    ("nts_str_append_slice", 0),
];

/// Which argument a runtime helper takes ownership of: [`RUNTIME_CONSUMES`].
pub(super) fn consumes(name: &str) -> Option<usize> {
    RUNTIME_CONSUMES
        .iter()
        .find(|&&(helper, _)| helper == name)
        .map(|&(_, slot)| slot)
}

/// The non-consuming twin of a runtime append that takes its left side over:
/// `nts_str_concat_number` for `nts_str_append_number`, and so for `_at`,
/// `_char_at`, `_char_code`, `_slice` and `_json_quoted`, and
/// `nts_str_concat_grown` for `nts_str_append` itself. What `rc` calls where
/// that side survives the call, as `+` stays `nts_concat` where
/// `nts_str_append` would need the left side to die.
const NON_CONSUMING_TWINS: &[(&str, &str)] = &[
    ("nts_str_append_number", "nts_str_concat_number"),
    ("nts_str_append_at", "nts_str_concat_at"),
    ("nts_str_append_char_at", "nts_str_concat_char_at"),
    ("nts_str_append_char_code", "nts_str_concat_char_code"),
    ("nts_str_append_slice", "nts_str_concat_slice"),
    ("nts_str_append_json_quoted", "nts_str_concat_json_quoted"),
    ("nts_str_append", "nts_str_concat_grown"),
];

/// The twin [`NON_CONSUMING_TWINS`] pairs with a consuming append.
pub(super) fn non_consuming_twin(name: &str) -> Option<&'static str> {
    NON_CONSUMING_TWINS
        .iter()
        .find(|&&(append, _)| append == name)
        .map(|&(_, twin)| twin)
}

/// Name the element a load or store is aimed at.
fn element(func: &Func, array: ValueId, index: ValueId) -> Slot {
    match slot_of(func, index) {
        Some(at) => Slot::At(array, at),
        None => Slot::Through(array, index),
    }
}

/// A store overwriting a slot a load came out of: the reference moves.
fn pair(
    held: &mut rustc_hash::FxHashMap<Slot, ValueId>,
    pairs: &mut rustc_hash::FxHashMap<ValueId, ValueId>,
    slot: Slot,
    store: ValueId,
    stored: ValueId,
) {
    if let Some(taken) = held.remove(&slot)
        && taken != stored
    {
        pairs.insert(store, taken);
    }
}

/// A slot a load can be taken out of, and a store aimed at.
///
/// A field is named by its container and its index. An element is named by its
/// array and either a constant or -- and this is the point -- the *value* the
/// index was computed into. Two reads of `slots[at]` with the same `at` are the
/// same slot, because SSA says one value is one number.
///
/// Two reads through *different* values might also be the same slot, which is
/// why a store through one gives up every element of that array rather than
/// only the one it names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Slot {
    Field(ValueId, u32),
    At(ValueId, u64),
    Through(ValueId, ValueId),
    /// A module binding, by index. Only its own `GlobalSet` or a callee that
    /// can store writes it: there is no pointer to it to write through.
    Global(u32),
}

struct Takes<'a> {
    live: &'a liveness::Liveness,
    exit: Exit,
    settled_globals: &'a rustc_hash::FxHashSet<u32>,
    effects: &'a super::slot_effects::SlotEffects,
    harmless: &'a rustc_hash::FxHashSet<String>,
    /// Loads whose append leaves the slot intact on refusal.
    appends: Option<&'a rustc_hash::FxHashMap<ValueId, ValueId>>,
}

impl Takes<'_> {
    fn append_refused(&self, func: &Func, from: BlockId, to: BlockId, load: ValueId) -> bool {
        self.appends
            .and_then(|appends| appends.get(&load))
            .is_some_and(|append| proves_null(func, from, to.0 as usize).contains(append))
    }
}

/// One linear append whose result goes back to the slot that supplied its left
/// operand. A carrier may mutate on success if refusal leaves it intact.
#[derive(Clone, Copy, Debug)]
pub struct SlotAppend {
    pub load: ValueId,
    pub append: ValueId,
    pub store: ValueId,
    /// The store cannot receive the refused result of the append.
    pub store_on_success: bool,
    block: usize,
}

/// Slot effects shared by the append and scalar-read proofs.
pub struct StringSlotProof<'a> {
    transfers: rustc_hash::FxHashMap<&'a str, Vec<SlotAppend>>,
    effects: Option<super::slot_effects::SlotEffects>,
}

impl std::fmt::Debug for StringSlotProof<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("StringSlotProof")
            .field("transfers", &self.transfers)
            .finish_non_exhaustive()
    }
}

/// Prove slot transfers for a backend that snapshots every other read. Unlike
/// reference counting, that backend can abandon a refused append even when
/// execution resumes: the slot still holds the old contents.
#[must_use]
pub fn string_slot_appends(program: &Program) -> StringSlotProof<'_> {
    let mut effects = None;
    let no_globals = rustc_hash::FxHashSet::default();
    let no_calls = rustc_hash::FxHashSet::default();
    let mut transfers = rustc_hash::FxHashMap::default();
    for func in &program.funcs {
        let mut candidates = append_stores(func);
        if candidates.is_empty() {
            continue;
        }
        let appends = candidates
            .iter()
            .map(|one| (one.load, one.append))
            .collect();
        let Ok(live) = liveness::analyze(func) else {
            continue;
        };
        let around = Takes {
            live: &live,
            exit: Exit::Unknown,
            settled_globals: &no_globals,
            effects: effects.get_or_insert_with(|| super::slot_effects::SlotEffects::of(program)),
            harmless: &no_calls,
            appends: Some(&appends),
        };
        let pairs = taking(func, &program.layouts, &around);
        candidates.retain(|one| pairs.get(&one.store) == Some(&one.load));
        if !candidates.is_empty() {
            let incoming = super::loops::predecessors(func);
            for one in &mut candidates {
                one.store_on_success =
                    !super::string_limit::may_refuse(program.string_limit, func, one.append)
                        || (one.block != 0
                            && !func.blocks[one.block].ops.contains(&one.append)
                            && !incoming[one.block].is_empty()
                            && incoming[one.block].iter().all(|(from, _)| {
                                append_succeeded_on_edge(func, *from, one.block, one.append)
                            }));
            }
            transfers.insert(func.name.as_str(), candidates);
        }
    }
    StringSlotProof { transfers, effects }
}

impl StringSlotProof<'_> {
    #[must_use]
    pub fn appends(&self, func: &Func) -> &[SlotAppend] {
        self.transfers
            .get(func.name.as_str())
            .map_or(&[], Vec::as_slice)
    }

    /// Loads used only for scalar observations before any possible change to
    /// their storage. An append changes the carrier at the concatenation,
    /// which can precede the HIR store.
    #[must_use]
    pub fn measurements(
        &self,
        func: &Func,
        eligible: impl Fn(ValueId) -> bool,
    ) -> rustc_hash::FxHashSet<ValueId> {
        let Some(effects) = &self.effects else {
            return rustc_hash::FxHashSet::default();
        };
        let storage = |load| match func.value(load).kind {
            OpKind::GlobalGet(global) => Some(super::slot_effects::Key::Global(global)),
            OpKind::FieldGet { object, field } => Some(effects.field(func, object, field)),
            _ => None,
        };
        let mut measured = rustc_hash::FxHashSet::default();
        let mut snapshots = rustc_hash::FxHashSet::default();
        for block in &func.blocks {
            for &value in &block.ops {
                match &func.value(value).kind {
                    OpKind::Length(of) | OpKind::StringUnitAt { string: of, .. } => {
                        if eligible(*of) {
                            measured.insert(*of);
                        }
                    }
                    other => snapshots.extend(super::operands_of(other)),
                }
            }
            snapshots.extend(super::operands_of_terminator(&block.terminator));
        }
        measured.retain(|load| !snapshots.contains(load));
        if measured.is_empty() {
            return measured;
        }
        let Ok(live) = liveness::analyze(func) else {
            return rustc_hash::FxHashSet::default();
        };
        let mutations: rustc_hash::FxHashMap<_, _> = self
            .appends(func)
            .iter()
            .filter_map(|one| Some((one.append, storage(one.load)?)))
            .collect();
        measured.retain(|&load| {
            let Some(slot) = storage(load) else {
                return false;
            };
            func.blocks.iter().enumerate().all(|(at, block)| {
                let id = BlockId(u32::try_from(at).expect("HIR block index"));
                let start = if live.live_in(id).contains(&load) {
                    0
                } else if let Some(position) = block.ops.iter().position(|&op| op == load) {
                    position + 1
                } else {
                    return true;
                };
                block
                    .ops
                    .iter()
                    .enumerate()
                    .skip(start)
                    .all(|(position, &op)| {
                        let writes = effects.access(func, op).stores;
                        let appends = mutations.get(&op).is_some_and(|&key| {
                            effects.reaches(&super::slot_effects::Reach::One(key), slot)
                        });
                        (!appends && !effects.reaches(&writes, slot))
                            || dies_at(func, &live, at, position, load)
                    })
            })
        });
        measured
    }
}

/// A store reached only by the success edge of the append's refusal test can
/// leave the carrier in its slot. Other paths may still need to store null.
fn append_succeeded_on_edge(func: &Func, from: BlockId, to: usize, append: ValueId) -> bool {
    let super::Terminator::Branch {
        then_target,
        else_target,
        ..
    } = func.blocks[from.0 as usize].terminator
    else {
        return false;
    };
    let other = match (then_target.0 as usize == to, else_target.0 as usize == to) {
        (true, false) => else_target,
        (false, true) => then_target,
        _ => return false,
    };
    proves_null(func, from, other.0 as usize).contains(&append)
}

fn append_stores(func: &Func) -> Vec<SlotAppend> {
    let stores: Vec<_> = func
        .blocks
        .iter()
        .enumerate()
        .flat_map(|(block, content)| content.ops.iter().map(move |&store| (block, store)))
        .filter_map(|(block, store)| {
            let (OpKind::GlobalSet { value: append, .. } | OpKind::FieldSet { value: append, .. }) =
                func.value(store).kind
            else {
                return None;
            };
            let OpKind::Binary {
                op: super::BinOp::Concat,
                lhs: load,
                ..
            } = func.value(append).kind
            else {
                return None;
            };
            (func.value(load).ty == HirType::Managed(ManagedType::String)
                && matches!(
                    func.value(load).kind,
                    OpKind::GlobalGet(_) | OpKind::FieldGet { .. }
                ))
            .then_some(SlotAppend {
                load,
                append,
                store,
                store_on_success: false,
                block,
            })
        })
        .collect();
    if stores.is_empty() {
        return stores;
    }
    let mut uses = vec![0u32; func.values.len()];
    for block in &func.blocks {
        for op in block.ops.iter().map(|&id| func.value(id)) {
            if super::string_limit::refused(func, op).is_none() {
                for value in super::operands_of(&op.kind) {
                    uses[value.0 as usize] += 1;
                }
            }
        }
        for value in super::operands_of_terminator(&block.terminator) {
            uses[value.0 as usize] += 1;
        }
    }
    stores
        .into_iter()
        .filter(|one| uses[one.load.0 as usize] == 1 && uses[one.append.0 as usize] == 1)
        .collect()
}

/// The pending takes that reach a block, agreed across every way in.
///
/// A predecessor must either carry the take, or say the value is not there on
/// its own edge -- in which case taking it costs nothing on that path.
///
/// A join is where `Towers#pushDisk` lives: it reads the slot, tests two things
/// about what it found, and stores in the block after both arms come back
/// together. One predecessor at a time could never get a take that far.
///
/// `rank` is each block's place in reverse postorder, which is the order the
/// walk visits them in.
fn arriving_at(
    func: &Func,
    at: usize,
    incoming: &[Vec<(BlockId, Vec<ValueId>)>],
    rank: &[usize],
    leaving: &[rustc_hash::FxHashMap<Slot, ValueId>],
    known_absent: &[rustc_hash::FxHashSet<ValueId>],
    around: &Takes<'_>,
) -> rustc_hash::FxHashMap<Slot, ValueId> {
    let mut ways_in = Vec::with_capacity(incoming[at].len());
    for (from, _) in &incoming[at] {
        let before = from.0 as usize;
        // A predecessor not yet visited is a back edge: it carries nothing, and
        // the meet below drops whatever it cannot vouch for. Visited means
        // earlier in reverse postorder, not lower-numbered: a block's number
        // is the order the lowering made it in, and `a && b` makes the test of
        // `b` after the block both tests' false edges reach -- which read as a
        // loop and lost the take in `Towers#pushDisk`.
        let reached = rank[before] < rank[at];
        let carried: rustc_hash::FxHashMap<Slot, ValueId> = if reached {
            let elsewhere: Vec<BlockId> = func.blocks[before]
                .terminator
                .successors()
                .into_iter()
                .filter(|to| to.0 as usize != at)
                .collect();
            leaving[before]
                .iter()
                .filter(|(_, pending)| {
                    elsewhere.iter().all(|to| {
                        // A block that ends the program is not somewhere a
                        // value has to be accounted for: nothing after it is
                        // observed. The same reason `slot_ownership` treats
                        // an operation in an unreachable block as unobserved.
                        //
                        // It is the terminator that says so, not the call. A
                        // `throw` the function *catches* is a jump to the
                        // handler and its edge is accounted for like any
                        // other; only one that leaves ends in `Unreachable`.
                        //
                        // And only where the product ends there too
                        // ([`Exit::Terminates`]). A Node addon's landing hands
                        // the throw back to a host that can call in again and
                        // read the slot, which would still name what the take
                        // moved out -- and an append that refused past the
                        // length limit has already given that up.
                        (around.exit == Exit::Terminates
                            && func.blocks.get(to.0 as usize).is_some_and(|block| {
                                matches!(block.terminator, super::Terminator::Unreachable)
                            }))
                            || proves_null(func, *from, to.0 as usize).contains(*pending)
                            || known_absent[before].contains(*pending)
                            || around.append_refused(func, *from, *to, **pending)
                    })
                })
                .map(|(slot, pending)| (*slot, *pending))
                .collect()
        } else {
            rustc_hash::FxHashMap::default()
        };
        let mut absent_here = proves_null(func, *from, at);
        if reached {
            absent_here.extend(known_absent[before].iter().copied());
        }
        ways_in.push((carried, absent_here));
    }
    // A take some way in carries, which every way in either carries too or
    // proves absent on its own edge. Whichever predecessor comes first is no
    // starting point: one where the value is null carries nothing and gives up
    // nothing, and starting from it lost the take on every path that did carry
    // one.
    let agreed = |slot: &Slot, pending: &ValueId| {
        ways_in
            .iter()
            .all(|(carried, absent)| carried.get(slot) == Some(pending) || absent.contains(pending))
    };
    ways_in
        .iter()
        .flat_map(|(carried, _)| carried.iter())
        .filter(|(slot, pending)| agreed(slot, pending))
        .map(|(slot, pending)| (*slot, *pending))
        .collect()
}

/// Store and load pairs eligible to take the slot's reference.
///
/// A load out of a slot that is overwritten before anything else can reach the
/// slot does not need to duplicate a count. The reference *moves* out of the
/// slot into the value, and the store that overwrites owes no release, because
/// by then the slot is holding nothing. Swift spells this `load [take]`, and it
/// is the third thing a load can be -- beside copying and borrowing, which are
/// the only two this pass could say before.
///
/// Borrowing cannot do this job. `swap` reads `pair.a` and has to keep it alive
/// *after* `pair.a` is overwritten, so there is no window in which the slot
/// still holds it and no borrow to be had. The 70 operations it took to move
/// two references between two slots were all of them this.
///
/// A slot is named by its container's *value* and its index. That is exact
/// rather than conservative -- one SSA value is one object, whatever its type
/// says, so the subclass hazard that makes `field_name` compare names does not
/// arise -- and two containers that are the same object under different values
/// simply fail to pair up, which costs precision and never correctness.
///
/// Pair a store with the most recent eligible load of that slot. Keeping that
/// load as a borrow leaves the slot responsible for the reference at the store.
/// An earlier load cannot take through that later read.
fn taking(
    func: &Func,
    layouts: &[Layout],
    around: &Takes<'_>,
) -> rustc_hash::FxHashMap<ValueId, ValueId> {
    let mut pairs = rustc_hash::FxHashMap::default();
    let incoming = super::loops::predecessors(func);
    let known_absent = absent_on_entry(func);
    let mut leaving: Vec<rustc_hash::FxHashMap<Slot, ValueId>> =
        vec![rustc_hash::FxHashMap::default(); func.blocks.len()];
    // Unreachable blocks rank last and are never walked, so nothing they hold
    // reaches anything.
    let order = super::verify::reverse_postorder(func);
    let mut rank = vec![usize::MAX; func.blocks.len()];
    for (place, block) in order.iter().enumerate() {
        rank[block.0 as usize] = place;
    }

    for at in order.iter().map(|block| block.0 as usize) {
        let block = &func.blocks[at];
        // A take says the slot has given up what it held. If the store that
        // overwrites the slot does not happen on some path, the slot still holds
        // the reference while the value claims it, and one of the two loses --
        // unless the value is null there, which costs nothing to claim. A
        // nullable reference in TypeScript is *tested* before it is used, so the
        // arm where the test says no is exactly where the compiler already knows
        // it is absent.
        //
        // That is the whole of `popDiskFrom`: read `slots[at]`, return early if
        // it is null, and otherwise overwrite the slot in the block after the
        // branch. See `arriving_at`.
        let mut held = arriving_at(func, at, &incoming, &rank, &leaving, &known_absent, around);
        for (position, &value) in block.ops.iter().enumerate() {
            let kind = &func.values[value.0 as usize].kind;
            // A store gives the slot it overwrites to the most recent load of
            // it, before anything else is asked of it.
            match kind {
                OpKind::FieldSet {
                    object,
                    field,
                    value: stored,
                    ..
                } => pair(
                    &mut held,
                    &mut pairs,
                    Slot::Field(*object, *field),
                    value,
                    *stored,
                ),
                OpKind::ArraySet {
                    array,
                    index,
                    value: stored,
                    ..
                } => {
                    let slot = element(func, *array, *index);
                    pair(&mut held, &mut pairs, slot, value, *stored);
                }
                OpKind::GlobalSet {
                    global,
                    value: stored,
                } => pair(&mut held, &mut pairs, Slot::Global(*global), value, *stored),
                _ => {}
            }
            ends_takes(func, around, &mut held, (at, position), value);
            match kind {
                OpKind::FieldGet { object, field, .. } => {
                    if counted(func, layouts, value) {
                        held.insert(Slot::Field(*object, *field), value);
                    }
                }
                OpKind::ArrayGet { array, index, .. } => {
                    if counted(func, layouts, value) {
                        held.insert(element(func, *array, *index), value);
                    }
                }
                // A settled global's load is a borrow already, and its one
                // store replaces a null ([`settled_globals`]): nothing to take.
                OpKind::GlobalGet(global) => {
                    if counted(func, layouts, value) && !around.settled_globals.contains(global) {
                        held.insert(Slot::Global(*global), value);
                    }
                }
                // A store to a module binding, or an open field store, gives
                // up what the slot held, which may be the container a held
                // field or element was read out of, so those give up as they
                // did before globals could be taken.
                OpKind::GlobalSet { .. } | OpKind::OpenFieldSet { .. } => {
                    held.retain(|held_slot, _| matches!(held_slot, Slot::Global(_)));
                }
                OpKind::FieldSet { .. } | OpKind::ArraySet { .. } | OpKind::Call { .. } => {}
                other => {
                    if !writes_no_slot(other) {
                        held.clear();
                    }
                }
            }
        }
        leaving[at] = held;
    }
    pairs
}

/// End every take `op` may reach before the store that would complete it.
///
/// A take leaves its slot naming a reference the slot no longer holds, so
/// the slot must neither be stored nor read until that store, and what may
/// do either is the one answer [`super::slot_effects`] gives for every pass:
///
/// - **A store of the slot ends the take.** A store through another value
///   naming the same object, or a callee whose closure stores that binding
///   or that field's storage, would give up the reference the take moved out.
///   Every element store ends every element take: two values naming arrays may
///   name one array. A call that only initializes stores no counted slot
///   (`initializing_only`), which is what keeps the take in `x = o.f; o.f = new
///   T(...)`.
/// - **A load of the slot ends the take once the taken value has died.**
///   While the value is still used after the load, or is what the operation
///   reads through, the string the slot names is alive and the load sees what
///   JavaScript does: `out = out + String.fromCodePoint(cp)` keeps its take
///   across the helper, and `text = text + describe()` across a callee that
///   reads `text`. After its last use released the value, or an append
///   consumed it, the slot names freed memory, and a callee reading it --
///   `peekAfter(n)` reading the binding the load took -- read the next
///   allocation there. A call handed the value as its last use may consume
///   it, so it counts as after the death.
///
/// Exceptional edges need no rule here: each is an explicit edge out of the
/// block, and [`arriving_at`] drops a take on any edge that leaves it behind
/// unless the program ends there.
fn ends_takes(
    func: &Func,
    around: &Takes<'_>,
    held: &mut rustc_hash::FxHashMap<Slot, ValueId>,
    (at, position): (usize, usize),
    op: ValueId,
) {
    if held.is_empty() {
        return;
    }
    let effects = around.effects;
    let kind = &func.values[op.0 as usize].kind;
    let access = effects.access(func, op);
    let initializes = matches!(
        kind,
        OpKind::Call {
            callee: super::Callee::Direct(name),
            ..
        } if around.harmless.contains(name)
    );
    let calls = matches!(kind, OpKind::Call { .. });
    held.retain(|slot, taken| {
        let key = match *slot {
            Slot::Global(global) => super::slot_effects::Key::Global(global),
            Slot::Field(object, field) => effects.field(func, object, field),
            Slot::At(..) | Slot::Through(..) => super::slot_effects::Key::Element,
        };
        if !initializes && effects.reaches(&access.stores, key) {
            return false;
        }
        !effects.reaches(&access.loads, key)
            || !dies_at(func, around.live, at, position, *taken)
            || (!calls && super::operands_of(kind).contains(taken))
    });
}

/// Whether an operation other than a load, a store or a call leaves every
/// slot a take is watching as it was.
///
/// `quiet` is the wrong question here, and asking it cost every take in `x =
/// o.f; o.f = new T(...)` -- the commonest shape there is. `quiet` means
/// "cannot store, call, allocate or suspend", because `inert` needs a
/// function that makes no garbage. What this needs is narrower: cannot write
/// a *slot*. An allocation writes nothing that already exists, and a
/// repackaging is one pointer under another name. A concatenation is an
/// allocation: it reads its operands and makes a new string. It is also what
/// the take is *for*: `o.s = o.s + x` hands the taken left side to the
/// append (`rc`'s concatenation arm), so clearing at it lost every
/// accumulator kept in a field or a module binding.
fn writes_no_slot(kind: &OpKind) -> bool {
    quiet(kind)
        || repackages(kind)
        || matches!(
            kind,
            OpKind::ObjectNew { .. }
                | OpKind::ArrayNew { .. }
                | OpKind::Binary {
                    op: super::BinOp::Concat,
                    ..
                }
                | OpKind::ConcatParts(_)
        )
}

/// Parameter slots a function takes ownership of.
///
/// The `consumes` column of record 0024's summary, for the functions that have
/// HIR to read it off -- `consumes` already answers it for the runtime helpers
/// that do not.
///
/// A parameter stored into a slot is one the callee is keeping. Today the callee
/// retains it, because a parameter is borrowed and a store needs a reference of
/// its own, and the caller releases the value a moment later: two operations to
/// move a reference across a call. `Piles#push` is that on every one of its
/// hundred and thirty eight calls, and `pushDisk` on every one of `awfy-towers`'
/// eight thousand.
///
/// # Exactly one store, dominating every return
///
/// The two sides have to agree unconditionally -- the callee stops retaining
/// whatever happens, so the caller must hand over a reference whatever happens.
/// That needs the store to run on *every* path out, which is what dominating
/// each `Return` means, and to run *once*, which is why a second store anywhere
/// disqualifies the parameter: two stores need two references and the caller is
/// handing over one.
/// Whether control can come back round to a block.
///
/// A store that takes the caller's reference may run once. Run it twice on one
/// handed-over reference and the second take is a reference nobody had.
fn reaches_itself(func: &Func, block: BlockId) -> bool {
    let mut seen = rustc_hash::FxHashSet::default();
    let mut front: Vec<BlockId> = func.blocks[block.0 as usize].terminator.successors();
    while let Some(at) = front.pop() {
        if at == block {
            return true;
        }
        if !seen.insert(at) {
            continue;
        }
        if let Some(next) = func.blocks.get(at.0 as usize) {
            front.extend(next.terminator.successors());
        }
    }
    false
}

fn consuming(func: &Func, layouts: &[Layout]) -> rustc_hash::FxHashSet<u32> {
    let mut consumed = rustc_hash::FxHashSet::default();
    let reachable = super::verify::reachable_blocks(func);
    let idom = super::verify::dominators(func, &reachable);
    let dominates = |over: BlockId, under: BlockId| {
        let mut at = Some(under);
        while let Some(block) = at {
            if block == over {
                return true;
            }
            at = idom[block.0 as usize];
        }
        false
    };

    for (slot, parameter) in func
        .parameter_values()
        .unwrap_or_default()
        .into_iter()
        .enumerate()
        .filter_map(|(slot, parameter)| parameter.map(|parameter| (slot, parameter)))
    {
        let Ok(slot) = u32::try_from(slot) else {
            continue;
        };
        if !counted(func, layouts, parameter) {
            continue;
        }
        let mut stores = Vec::new();
        for (at, block) in func.blocks.iter().enumerate() {
            for value in &block.ops {
                let put = match &func.values[value.0 as usize].kind {
                    OpKind::FieldSet { value: put, .. }
                    | OpKind::ArraySet { value: put, .. }
                    | OpKind::GlobalSet { value: put, .. } => *put,
                    _ => continue,
                };
                if put == parameter {
                    stores.push(BlockId(u32::try_from(at).unwrap_or(u32::MAX)));
                }
            }
        }
        // One block, however many stores are in it.
        //
        // A constructor puts the same argument in two slots -- `this.label` and
        // `this.spare` -- and needed two references where the caller was
        // holding one, so it retained twice and the caller released after. The
        // arithmetic never needed that: the callee needs one reference per
        // slot, is handed one, and owes itself the rest. `rc` already emits
        // exactly that, because at most one store per value may claim the
        // value's death and every other store copies.
        //
        // What the stores may not do is disagree about *whether* they ran. Two
        // stores on two arms of a branch would each want the handed-over
        // reference, and the arm that did not take it would leak. One block
        // that dominates every return means all of them ran, once.
        let Some(only) = stores.first().copied() else {
            continue;
        };
        if stores.iter().any(|at| *at != only) || reaches_itself(func, only) {
            continue;
        }
        let returns_covered = func
            .blocks
            .iter()
            .enumerate()
            .filter(|(at, block)| {
                matches!(block.terminator, super::Terminator::Return(_))
                    && reachable.contains(&BlockId(u32::try_from(*at).unwrap_or(u32::MAX)))
            })
            .all(|(at, _)| dominates(only, BlockId(u32::try_from(at).unwrap_or(u32::MAX))));
        if returns_covered {
            consumed.insert(slot);
        }
    }
    consumed
}

/// [`consuming`]'s answer widened to the strings a function appends onto: a
/// least fixpoint over the program's direct calls, starting from the stores.
///
/// `function add(out: string, piece: string) { return out + piece }` borrowed
/// `out`, so `out + piece` could not hand `out` to `nts_str_append`, and a
/// caller writing `s = add(s, piece)` round a loop copied the whole of `s`
/// every time: quadratic where `s += piece` is linear. A string parameter
/// whose one use is the left side of a concatenation is one the function is
/// about to give away, and taking it over lets the concatenation append in
/// place, the count deciding whether it may.
///
/// The rule, per parameter ([`appended_on_every_path`]): a counted string read
/// only as the left operand of a concatenation, or as an argument in a slot
/// its callee takes over -- a direct callee's by this fixpoint, a runtime
/// helper's by its declared contract ([`consumes`]) -- exactly once on every
/// path to a return and never round a loop. The second form is what chains a
/// builder that hands its accumulation on, and it is why this is a fixpoint: a
/// slot is taken over only once a callee's has been, so a cycle of functions
/// handing a string round with nothing appending it takes none, and the
/// iteration ends because each round only adds slots. `lent` functions keep
/// borrowing, as they do for stores: a caller that cannot see which body it
/// calls cannot hand over.
///
/// Then the callers have their say ([`handed_by_every_caller`]): a slot stays
/// taken over only where every direct caller hands it a string it gives away
/// at the call.
fn appended_parameters(
    program: &Program,
    layouts: &[Layout],
    lent: &rustc_hash::FxHashSet<&str>,
    stored: rustc_hash::FxHashMap<String, rustc_hash::FxHashSet<u32>>,
) -> rustc_hash::FxHashMap<String, rustc_hash::FxHashSet<u32>> {
    let mut consumes = stored.clone();
    loop {
        let mut added = Vec::new();
        for func in program
            .funcs
            .iter()
            .filter(|func| !lent.contains(func.name.as_str()))
        {
            for slot in appended_on_every_path(func, layouts, &consumes) {
                added.push((func.name.clone(), slot));
            }
        }
        let mut changed = false;
        for (name, slot) in added {
            changed |= consumes.entry(name).or_default().insert(slot);
        }
        if !changed {
            break;
        }
    }
    let mut appended: rustc_hash::FxHashMap<String, rustc_hash::FxHashSet<u32>> =
        rustc_hash::FxHashMap::default();
    for (name, slots) in &consumes {
        let kept = stored.get(name);
        let extra: rustc_hash::FxHashSet<u32> = slots
            .iter()
            .copied()
            .filter(|slot| !kept.is_some_and(|kept| kept.contains(slot)))
            .collect();
        if !extra.is_empty() {
            appended.insert(name.clone(), extra);
        }
    }
    let appended = handed_by_every_caller(program, &stored, appended);
    let mut consumes = stored;
    for (name, slots) in appended {
        consumes.entry(name).or_default().extend(slots);
    }
    consumes
}

/// The string parameters of `func` it gives away on every path, given what
/// its callees already take over (`consumes`). See [`appended_parameters`].
fn appended_on_every_path(
    func: &Func,
    layouts: &[Layout],
    consumes: &rustc_hash::FxHashMap<String, rustc_hash::FxHashSet<u32>>,
) -> Vec<u32> {
    let taken = consumes.get(&func.name);
    let reachable = super::verify::reachable_blocks(func);
    string_parameters(func, layouts)
        .into_iter()
        .filter(|(slot, _)| !taken.is_some_and(|taken| taken.contains(slot)))
        .filter(|(_, parameter)| gives_away(func, &reachable, *parameter, consumes))
        .map(|(slot, _)| slot)
        .collect()
}

/// Each counted string parameter of `func`, by slot.
fn string_parameters(func: &Func, layouts: &[Layout]) -> Vec<(u32, ValueId)> {
    func.parameter_values()
        .unwrap_or_default()
        .into_iter()
        .enumerate()
        .filter_map(|(slot, parameter)| Some((u32::try_from(slot).ok()?, parameter?)))
        .filter(|(_, parameter)| {
            func.values[parameter.0 as usize].ty == super::HirType::Managed(ManagedType::String)
                && counted(func, layouts, *parameter)
        })
        .collect()
}

/// Whether `func` gives `parameter` away exactly once on every path to a
/// return, never round a loop, given what its callees take over.
fn gives_away(
    func: &Func,
    reachable: &rustc_hash::FxHashSet<BlockId>,
    parameter: ValueId,
    consumes: &rustc_hash::FxHashMap<String, rustc_hash::FxHashSet<u32>>,
) -> bool {
    // Where it is read, each read one that gives it away. A length read is a
    // scalar the string-limit check takes before the concatenation; it keeps
    // nothing, so it is allowed wherever the string has not been given yet.
    let mut reads: Vec<BlockId> = Vec::new();
    let mut lengths: Vec<(BlockId, usize)> = Vec::new();
    let mut given_at: rustc_hash::FxHashMap<BlockId, usize> = rustc_hash::FxHashMap::default();
    for (at, block) in func.blocks.iter().enumerate() {
        let here = BlockId(u32::try_from(at).unwrap_or(u32::MAX));
        if !reachable.contains(&here) {
            continue;
        }
        for (position, value) in block.ops.iter().enumerate() {
            let kind = &func.values[value.0 as usize].kind;
            if matches!(kind, OpKind::Length(read) if *read == parameter) {
                lengths.push((here, position));
                continue;
            }
            let uses = super::operands_of(kind)
                .iter()
                .filter(|operand| **operand == parameter)
                .count();
            if uses == 0 {
                continue;
            }
            // Each read gives it away (see [`gives`]): `out + String(n)` sent
            // to `nts_str_append_number(out, n)` gives `out` away as the
            // concatenation did.
            let handed = uses == 1 && gives(kind, parameter, consumes);
            if !handed {
                return false;
            }
            reads.push(here);
            given_at.insert(here, position);
        }
        if super::operands_of_terminator(&block.terminator).contains(&parameter) {
            return false;
        }
    }
    once_on_every_path(func, &reads)
        && lengths
            .iter()
            .all(|&(block, position)| read_before_given(func, &given_at, block, position))
}

/// Whether a read at `position` in `block` comes before every op that gives
/// the string away: none earlier in its own block, and none in a block that
/// reaches it.
fn read_before_given(
    func: &Func,
    given_at: &rustc_hash::FxHashMap<BlockId, usize>,
    block: BlockId,
    position: usize,
) -> bool {
    if given_at.get(&block).is_some_and(|&given| given < position) {
        return false;
    }
    let mut seen = rustc_hash::FxHashSet::default();
    let mut front: Vec<BlockId> = given_at
        .keys()
        .flat_map(|from| func.blocks[from.0 as usize].terminator.successors())
        .collect();
    while let Some(at) = front.pop() {
        if at == block {
            return false;
        }
        if seen.insert(at) {
            front.extend(func.blocks[at.0 as usize].terminator.successors());
        }
    }
    true
}

/// Of the slots [`appended_parameters`] found, the ones every direct caller
/// hands a string to that it gives away at the call: a greatest fixpoint,
/// dropping a slot where some caller keeps its argument and every slot whose
/// body relied on one dropped.
///
/// A caller that keeps its string -- reads it after the call, or holds it
/// only because a container or its own caller does -- has to retain it to hand
/// it over, so the count is two and the callee can never write in place: it
/// copies and gives the extra reference back, a retain and a release for
/// nothing. tests/memory/a-string-taken-over-by-a-call-that-throws paid 12 of
/// them, one a call. So one keeping caller leaves the parameter borrowed for
/// every caller; a borrowing copy of the function per such caller would keep
/// both, and is left until a row shows a function called both ways.
fn handed_by_every_caller(
    program: &Program,
    stored: &rustc_hash::FxHashMap<String, rustc_hash::FxHashSet<u32>>,
    mut appended: rustc_hash::FxHashMap<String, rustc_hash::FxHashSet<u32>>,
) -> rustc_hash::FxHashMap<String, rustc_hash::FxHashSet<u32>> {
    let mut lives: rustc_hash::FxHashMap<usize, Result<liveness::Liveness, liveness::Failure>> =
        rustc_hash::FxHashMap::default();
    loop {
        let mut consumes = stored.clone();
        for (name, slots) in &appended {
            consumes
                .entry(name.clone())
                .or_default()
                .extend(slots.iter().copied());
        }
        let mut dropped: Vec<(String, u32)> = Vec::new();
        for func in &program.funcs {
            let Some(slots) = appended.get(&func.name) else {
                continue;
            };
            let parameters = func.parameter_values().unwrap_or_default();
            let reachable = super::verify::reachable_blocks(func);
            for &slot in slots {
                let given = parameters
                    .get(slot as usize)
                    .copied()
                    .flatten()
                    .is_some_and(|parameter| gives_away(func, &reachable, parameter, &consumes));
                if !given {
                    dropped.push((func.name.clone(), slot));
                }
            }
        }
        for (at, func) in program.funcs.iter().enumerate() {
            // A region's clone counts nothing and hands nothing over
            // (`regions::is_clone`): what it passes is the region's.
            let clone = super::regions::is_clone(&func.name);
            for (index, block) in func.blocks.iter().enumerate() {
                for (position, value) in block.ops.iter().enumerate() {
                    let OpKind::Call {
                        callee: super::Callee::Direct(callee),
                        args,
                        ..
                    } = &func.values[value.0 as usize].kind
                    else {
                        continue;
                    };
                    let Some(slots) = appended.get(callee) else {
                        continue;
                    };
                    for &slot in slots {
                        let Some(&argument) = args.get(slot as usize) else {
                            continue;
                        };
                        let live = lives.entry(at).or_insert_with(|| {
                            liveness::analyze(func).map_err(liveness::Failure::for_optional)
                        });
                        let handed = !clone
                            && args.iter().filter(|arg| **arg == argument).count() == 1
                            && live
                                .as_ref()
                                .is_ok_and(|live| dies_at(func, live, index, position, argument))
                            && fresh(
                                func,
                                argument,
                                &consumes,
                                &mut rustc_hash::FxHashSet::default(),
                            );
                        if !handed {
                            dropped.push((callee.clone(), slot));
                        }
                    }
                }
            }
        }
        if dropped.is_empty() {
            return appended;
        }
        for (name, slot) in dropped {
            if let Some(slots) = appended.get_mut(&name) {
                slots.remove(&slot);
            }
        }
        appended.retain(|_, slots| !slots.is_empty());
    }
}

/// Whether nothing reads `value` after the op at `position` in block `index`:
/// not a later op there, not its terminator, and not a successor.
pub(super) fn dies_at(
    func: &Func,
    live: &liveness::Liveness,
    index: usize,
    position: usize,
    value: ValueId,
) -> bool {
    let block = &func.blocks[index];
    !block.ops[position + 1..]
        .iter()
        .any(|op| super::operands_of(&func.values[op.0 as usize].kind).contains(&value))
        && !super::operands_of_terminator(&block.terminator).contains(&value)
        && !live
            .live_out(BlockId(u32::try_from(index).unwrap_or(u32::MAX)))
            .contains(&value)
}

/// Whether a caller holds a reference of its own to `value` that nobody else
/// does: one it made (a call's answer, a concatenation, an allocation), a
/// literal (which has no count to give), a parameter it takes over itself, or
/// a block parameter every edge brings one of those to. A load is held by its
/// container as well, so handing it over takes a retain.
pub(super) fn fresh(
    func: &Func,
    value: ValueId,
    consumes: &rustc_hash::FxHashMap<String, rustc_hash::FxHashSet<u32>>,
    seen: &mut rustc_hash::FxHashSet<ValueId>,
) -> bool {
    let kind = &func.values[value.0 as usize].kind;
    match kind {
        OpKind::Param(slot) => consumes
            .get(&func.name)
            .is_some_and(|slots| slots.contains(slot)),
        OpKind::ConstString(_) | OpKind::ConstTemplate { .. } => true,
        OpKind::BlockParam(slot) => {
            if !seen.insert(value) {
                return true;
            }
            let Some(block) = func
                .blocks
                .iter()
                .position(|block| block.params.contains(&value))
            else {
                return false;
            };
            arriving_on(func, block, *slot as usize).is_some_and(|arriving| {
                arriving
                    .into_iter()
                    .all(|argument| fresh(func, argument, consumes, seen))
            })
        }
        _ => produces_owned(kind),
    }
}

/// Whether the blocks `reads` lists -- one entry per read -- are passed
/// exactly once on every path to a return: no two reads in one block or on one
/// path, none round a loop, and no path from the entry to a return around them.
fn once_on_every_path(func: &Func, reads: &[BlockId]) -> bool {
    let distinct: rustc_hash::FxHashSet<BlockId> = reads.iter().copied().collect();
    if reads.is_empty() || distinct.len() != reads.len() {
        return false;
    }
    if reads.iter().any(|read| reaches_itself(func, *read)) {
        return false;
    }
    // Exclusive: no read reaches another.
    let reaches = |from: BlockId, to: BlockId| {
        let mut seen = rustc_hash::FxHashSet::default();
        let mut front = func.blocks[from.0 as usize].terminator.successors();
        while let Some(at) = front.pop() {
            if at == to {
                return true;
            }
            if seen.insert(at) {
                front.extend(func.blocks[at.0 as usize].terminator.successors());
            }
        }
        false
    };
    if reads
        .iter()
        .any(|from| reads.iter().any(|to| from != to && reaches(*from, *to)))
    {
        return false;
    }
    // Covering: walked from the entry around the reads, no return is reached.
    // No one read has to stand in front of each return -- `isFinite(v) ?
    // String(v) : "null"` appended reads the string once in each arm, and the
    // arms meet before the one return -- so this is a walk rather than a
    // dominance test, which refused exactly that shape.
    let mut seen = rustc_hash::FxHashSet::default();
    let mut front = vec![BlockId(0)];
    while let Some(at) = front.pop() {
        if distinct.contains(&at) || !seen.insert(at) {
            continue;
        }
        let block = &func.blocks[at.0 as usize];
        if matches!(block.terminator, super::Terminator::Return(_)) {
            return false;
        }
        front.extend(block.terminator.successors());
    }
    true
}

/// Callees that hand back one of their own parameters.
///
/// The `returns` column of record 0024's per-function summary. A parameter is
/// borrowed -- the caller holds it for the length of the call -- so a function
/// that returns one is handing back something the caller is already holding.
/// Today it retains before returning and the caller releases afterwards, which
/// is two operations to give somebody a reference they never let go of.
///
/// Restricted to inert functions, which is where the pattern lives: accessors,
/// pickers, and the small helpers a traversal is made of. An inert function
/// cannot store, call or allocate, so there is nothing it could do to the
/// argument between taking it and handing it back -- and it is the path whose
/// counting is decided in one place, `count_only_returns`, rather than woven
/// through the general one.
///
/// Every counted return must be a parameter. A function returning a parameter
/// on one path and something fresh on another hands back two different kinds of
/// thing, and the caller has one decision to make.
/// Runtime helpers whose result is the receiver they were handed.
///
/// [`hands_back_a_parameter`] reads the program's own functions, and these are
/// not among them: they are C, and the compiler knows them by name only. Each
/// returns its receiver because JavaScript says the call evaluates to it --
/// `m.set(k, v)` *is* `m`, which is what lets `m.set(a, 1).set(b, 2)` chain --
/// and almost every call site throws that away.
///
/// Unnamed here, each discarded result cost a retain in the callee and a
/// release in the caller for a reference the caller held the whole time. On
/// `map-and-set` that was 436,590 calls into `nts_release`, an eighth of the
/// benchmark, to hand back a table that was never going anywhere.
///
/// Adding a name here is half a change. The callee has to stop retaining, or
/// the count goes the other way -- see `nts_map_same` and `nts_array_same`,
/// which is where the retain used to be and why.
const RUNTIME_HANDS_BACK: &[&str] = &[
    // A guard returns the original array without retaining it.
    "nts_array_writable",
    // An element read from a holey array, handed back unless it was the hole
    // (`hir::holes`): the sentinel is immortal and its `undefined` is null.
    "nts_array_hole_checked",
    "nts_array_hole_read",
    // The same for a tagged element, whose mark is an `undefined`.
    "nts_array_hole_read_value",
    "nts_array_of_values",
    "nts_array_fill",
    "nts_array_fill_bool",
    "nts_array_fill_ref",
    "nts_array_fill_foreign",
    "nts_array_fill_value",
    "nts_array_reverse",
    "nts_array_reverse_bool",
    "nts_array_reverse_ref",
    "nts_array_reverse_value",
    // Missing from here until 2026-09-25, while it returned through
    // `nts_array_same` like the rest: every `xs.sort()` released the array
    // twice. Both releases came after the last read while a release waited
    // for the block's end; releasing at the last use freed the array before
    // `xs[1]` read it.
    "nts_array_sort_str",
    // `Object.assign(target, source)`, which answers the target. Missing on
    // the day it landed, and found the same way `sort` was; the test below
    // now reads the runtime for any helper like it.
    "nts_map_extend",
    "nts_map_set",
    super::tables::SET_F64,
    // `set` through an entry (`hir::entries`), which answers what `set` does.
    "nts_map_entry_set",
    super::tables::ENTRY_SET_F64,
    super::substring::MAP_ENTRY_SET,
    super::substring::MAP_ENTRY_SET_F64,
    "nts_set_add",
    super::tables::SET_ADD_F64,
];

/// Whether a runtime helper answers its first argument itself, the contract of
/// [`RUNTIME_HANDS_BACK`]: the same object, with no count of its own.
pub(super) fn runtime_hands_back(name: &str) -> bool {
    RUNTIME_HANDS_BACK.contains(&name)
}

/// Runtime helpers whose result is a reference read **out of a slot of** one of
/// their arguments.
///
/// Not the argument itself, which is what [`RUNTIME_HANDS_BACK`] names. A
/// promise's fulfilled value and its rejection reason are *fields*, and the
/// ownership consequence is identical for the reason `is_load`'s neighbours
/// give: the reference belongs to the slot, the slot's container is an operand
/// of this call, and the caller is holding it. So it is merged into the same set
/// and gets the same `safely()` question.
///
/// **The callee is right and the caller was wrong**, which is why this list
/// exists rather than three retains in the runtime. `runtime/c/tests/erased.c`
/// asserts the contract deliberately -- *"reading does not retain again"* and
/// *"releasing the promise releases the string"* -- with a comment stating that a
/// reference "is retained on the way in and released with the promise, through
/// the slot the descriptor already knows about". `nts_promise_fulfill` and
/// `nts_promise_reject` each retain, so the promise owns exactly one count.
///
/// Without this the result was `Produced`, and the comment at that arm already
/// says what that is: *"`Produced` would be wrong and is a use-after-free: the
/// callee stops retaining unconditionally, so there is no reference here to have
/// been produced."* True of these three as written, and it was.
///
/// Found under `--rc` with `ASan` by the GTK lane, from
/// `g_file_make_directory_finish` failing an assertion on a heap corrupted long
/// before. It reduces to **`await` on a promise fulfilled with an object** --
/// twelve lines, no rejection, no `catch` -- which is the most ordinary async
/// shape there is. Invisible without RC, the cycle collector reaching the
/// promise at a checkpoint, and the freed bytes reused.
const RUNTIME_LENDS_A_SLOT: &[&str] = &[
    // The object holding an Objective-C instance's fields, which its ivar
    // holds: a slot of the receiver, and the receiver is an operand.
    "nts_objc_state",
    // A GObject subclass's, which its instance holds at the offset its
    // registration gave: a slot of the receiver, as the Objective-C one is.
    "nts_gobject_state",
    // A composed Windows Runtime instance's, which its outer object holds.
    "nts_com_state",
    "nts_promise_value",
    "nts_promise_reference",
    "nts_promise_reason",
];

fn hands_back_a_parameter(program: &Program, layouts: &[Layout]) -> rustc_hash::FxHashSet<String> {
    program
        .funcs
        .iter()
        .filter(|func| inert(func))
        .filter(|func| {
            let mut any = false;
            let every = func.blocks.iter().all(|block| {
                let super::Terminator::Return(Some(value)) = block.terminator else {
                    return true;
                };
                if !counted(func, layouts, value) {
                    return true;
                }
                any = true;
                matches!(func.values[value.0 as usize].kind, OpKind::Param(_))
            });
            any && every
        })
        .map(|func| func.name.clone())
        .chain(RUNTIME_HANDS_BACK.iter().map(|name| (*name).to_string()))
        .chain(RUNTIME_LENDS_A_SLOT.iter().map(|name| (*name).to_string()))
        .collect()
}

/// Reading a reference out of a slot.
///
/// A global is a slot like a field is, and the strongest case of the rule: it
/// outlives every function, so a reference read out of one is owned by the
/// global and not by the reader.
/// Whether an operation renames a reference rather than producing one.
///
/// `Erase` packs a pointer beside a tag and `Unerase` reads it back out.
/// Neither allocates and neither copies, so the result is the operand under
/// another name -- which makes it borrowable on exactly the terms a load is:
/// what it names is kept alive by whoever was already keeping the operand
/// alive, and a store *of* it is still a transfer that owes a reference of its
/// own, which `borrows_safely` refuses for it as it does for a load.
///
/// Worth naming because it was not free. `erased-slot` puts a box into an
/// `unknown` and reads it straight back out, and paid four counting operations
/// per object for a round trip that moves no memory: a retain for the erased
/// name, a retain for the unerased one, and both given back.
/// Whether a counted handle converted to another counted type -- a `GtkBox *`
/// as the `GtkWidget *` an inherited method takes -- can borrow the reference
/// the handle holds rather than take one of its own.
///
/// It is the same object, and liveness keeps the handle alive wherever the
/// view is used (`viewed` there), so what the view needs is that the handle's
/// reference is one nothing else can end early: a parameter, which the caller
/// holds for the call; a foreign call's result that this function reads,
/// which it owns and gives back only where liveness says it dies; or a
/// borrow that crosses its whole life ([`slot_ownership`]) -- a load whose
/// slot survives everything reachable after it, not only its own uses, and a
/// block parameter whose anchors liveness stretches over the view as it does
/// over the borrow. A chain of views goes back to its handle. Anything else --
/// a load borrowed block by block (`borrows_safely`, argued over its direct
/// uses only) -- takes its own, as before.
///
/// `box.get_visible()` in a loop paid `g_object_ref_sink` and
/// `g_object_unref` for the upcast receiver on every call: 45-55 ns against
/// 5-6 ns for the call alone, measured against GTK. The crossing case is the
/// common one: a handle a closure captured is a load from its environment,
/// and `benchmarks/gtk`'s `method` row went from 20.3 ns to 4.1 (C: 7.3). A view that escapes -- is
/// stored, returned, passed on an edge -- is retained there, as any borrowed
/// value is.
fn views_borrow(func: &Func, value: ValueId, crossing: &rustc_hash::FxHashSet<ValueId>) -> bool {
    let counted = |v: ValueId| func.values[v.0 as usize].ty.counting().is_some();
    if !eliding() || !counted(value) {
        return false;
    }
    let mut at = value;
    // Bounded: a chain of views is as long as a class hierarchy.
    for _ in 0..64 {
        let (OpKind::Convert(operand) | OpKind::FieldView { value: operand, .. }) =
            func.values[at.0 as usize].kind
        else {
            break;
        };
        if !counted(operand) {
            return false;
        }
        at = operand;
    }
    if at == value {
        return false;
    }
    crossing.contains(&at)
        || matches!(
            func.values[at.0 as usize].kind,
            OpKind::Param(_)
                | OpKind::Call {
                    callee: super::Callee::Native(_),
                    ..
                }
        )
}

/// Whether a value is an erasure, or a read-back of one, of something borrowed
/// for its whole life.
///
/// An erased value is exactly what it wraps, seen through a tag
/// (`counted_from`), so it is good for as long as the borrow it wraps: a
/// class test on an element read out of an array and the narrowing that test
/// licenses (`x instanceof C`, `class_sets`) need no count of their own.
/// Without this the erasure took the count the borrow had just saved, and kept
/// a retain and a release around every arm of a guarded call.
fn repackages_a_crossing_borrow(
    func: &Func,
    value: ValueId,
    crossing: &rustc_hash::FxHashSet<ValueId>,
) -> bool {
    let mut at = value;
    // Bounded: a chain of repackagings is an erasure and a read-back.
    for _ in 0..8 {
        let (OpKind::Erase { value: inner, .. } | OpKind::Unerase { value: inner, .. }) =
            func.values[at.0 as usize].kind
        else {
            break;
        };
        at = inner;
    }
    at != value && crossing.contains(&at)
}

pub(super) fn repackages(kind: &OpKind) -> bool {
    renamed_from(kind).is_some()
}

pub(super) fn is_load(kind: &OpKind) -> bool {
    matches!(
        kind,
        OpKind::FieldGet { .. } | OpKind::ArrayGet { .. } | OpKind::GlobalGet(_)
    )
}

/// Whether a load can read the slot rather than take a reference of its own.
///
/// # The argument
///
/// The reference this produces belongs to the slot it came out of, and the
/// container of that slot is alive here -- it is an operand of the load, and
/// this function owns it or borrows it from someone who does. So the value is
/// good for as long as the slot still holds it and the container still exists.
///
/// Both hold across a stretch of straight-line code with no call, no store and
/// no release in it: nothing can run that would overwrite the slot, nothing here
/// overwrites it, and nothing gives up the container. So a load whose last use
/// falls inside such a stretch needs no retain, and therefore no release.
///
/// # What it turns down
///
/// A value used *by* a call, which is the common `o.field.method()`. The callee
/// could reach the container by some path this does not track and overwrite the
/// slot, and the borrowed reference would be the only thing holding what used to
/// be there. Ruling that out needs to know what a callee can reach, which is a
/// larger analysis than this one; passing an owned reference is what it costs
/// not to have it.
///
/// A value that outlives the block, for the same reason as the rest of this
/// module: what happens on the far side of an edge is not something a local rule
/// gets to assume.
fn borrows_safely(
    func: &Func,
    windows: &Windows,
    at: usize,
    value: ValueId,
    block: BlockId,
    around: &Surroundings<'_>,
) -> bool {
    if !eliding() || !around.live.dies_in(block, value) {
        return false;
    }
    // Handed on by the terminator, so its reference goes somewhere.
    if windows.reads.by_terminator.contains(&value) {
        return false;
    }
    // From the op after this one to the last that reads it or a view of it,
    // nothing may end the borrow (see [`Ends`]); a store into this value of
    // something else does not, and every one of those reads it, so all of them
    // fall inside.
    let last = windows.covered.get(&value).copied().unwrap_or(at).max(at);
    let within = |before: &[u32]| before[last + 1] - before[at + 1];
    within(&windows.ending) == 0
        && (parameter_field(func, value) || within(&windows.ending_unless_a_field) == 0)
        && within(&windows.stores) == windows.stores_into.get(&value).copied().unwrap_or(0)
}

/// Where each value of one block is last read: the position of the last op
/// that reads it, and whether the terminator reads it.
///
/// Read once per block, so that "does anything after here read it" is a
/// lookup. Asked of every value a block makes, a scan of the rest of the block
/// for each was the block's ops squared, with an operand list allocated per
/// pair: jetstream-flight-planner's module initializer is one block of 84k
/// entries, and under `--rc` it was still compiling after 21.9 CPU minutes.
pub(super) struct LastReads {
    last: rustc_hash::FxHashMap<ValueId, usize>,
    by_terminator: rustc_hash::FxHashSet<ValueId>,
}

impl LastReads {
    pub(super) fn of(func: &Func, ops: &[ValueId], terminator: &super::Terminator) -> Self {
        let mut last = rustc_hash::FxHashMap::default();
        for (at, op) in ops.iter().enumerate() {
            super::verify::reads(&func.values[op.0 as usize].kind).each(|value| {
                last.insert(value, at);
            });
        }
        let by_terminator = super::operands_of_terminator(terminator)
            .into_iter()
            .collect();
        Self {
            last,
            by_terminator,
        }
    }

    /// The same, where a store that ends a take reads the value held for it.
    pub(super) fn closing(mut self, ops: &[ValueId], closings: &taken_slots::Closings) -> Self {
        for (at, op) in ops.iter().enumerate() {
            if let Some(held) = closings.held_until(*op) {
                self.last.insert(held, at);
            }
        }
        self
    }

    /// Whether an op after position `at`, or the terminator, reads `value`.
    pub(super) fn read_after(&self, at: usize, value: ValueId) -> bool {
        self.by_terminator.contains(&value) || self.last.get(&value).is_some_and(|last| *last > at)
    }
}

/// What can end a borrow, op by op: what [`borrows_safely`] asks of every op
/// between a borrowed value and its last read.
enum Ends {
    /// Nothing: no call that can store or release, and no store.
    Nothing,
    /// Every borrow: a call that can overwrite a slot or give up a reference.
    Every,
    /// Every borrow but one read out of a field of a parameter: a runtime
    /// array helper writes element storage and runs no program code, so it
    /// cannot overwrite a field, and it cannot give up a parameter, which the
    /// caller holds. `app.rows.splice(i, 1)` borrows `app.rows` across the
    /// call -- see `keeps_field_borrows`.
    UnlessAParameterField,
    /// A store, which ends every borrow but one of its own receiver.
    ///
    /// A store *into* a value cannot invalidate it. It overwrites a slot inside
    /// the container and leaves the reference that names the container alone:
    /// `piles[i] = disk` overwrites an element, and `piles` is still held by the
    /// `this.piles` it was read from. What a store *can* invalidate is a borrow
    /// read from the slot being written -- and that is a different value, which
    /// this still refuses because the container of that store is not it.
    /// Storing the borrowed value itself is a transfer, and a transfer needs a
    /// reference of its own however the store is aimed.
    Store { into: ValueId, stored: ValueId },
}

impl Ends {
    fn of(kind: &OpKind, around: &Surroundings<'_>) -> Self {
        let every = |ends: bool| if ends { Self::Every } else { Self::Nothing };
        match kind {
            // A callee that stores nothing, anywhere it can reach, cannot
            // overwrite the slot this was read from -- see `mutating`.
            OpKind::Call {
                callee: super::Callee::Direct(name),
                ..
            } => every(around.mutates.contains(name)),
            // A dispatch, where the callee is a slot rather than a name. Safe
            // when no implementation in the slot stores anything -- the same
            // question `mutates` answers for a direct call, asked of the whole
            // set because that is what can be reached.
            OpKind::Call {
                callee: super::Callee::Virtual { slot, .. },
                ..
            } => every(around.mutating_slots.contains(slot)),
            // A helper that stores nothing and releases nothing, or writes
            // only its table, cannot overwrite a slot a borrow was read from
            // ([`HelperEffect`]), so nothing borrowed can end in it.
            OpKind::Call {
                callee: super::Callee::External(name),
                ..
            } => match HelperEffect::of(kind, name, around.exit, around.foreign_counts) {
                HelperEffect::Nothing => Self::Nothing,
                HelperEffect::Elements => Self::UnlessAParameterField,
                HelperEffect::Every => Self::Every,
            },
            // A call nothing names, and a release: giving up a reference can
            // free what a borrow rests on.
            OpKind::Call { .. } | OpKind::Release(_) => Self::Every,
            OpKind::FieldSet {
                object: into,
                value: stored,
                ..
            }
            | OpKind::ArraySet {
                array: into,
                value: stored,
                ..
            }
            | OpKind::OpenFieldSet {
                object: into,
                value: stored,
                ..
            } => Self::Store {
                into: *into,
                stored: *stored,
            },
            // A global's store overwrites its slot and gives up what the slot
            // held: a load of that global, or the container of a value read
            // out of it, is freed under the borrow. With no alias facts here
            // that ends every borrow, as a callee's store does (`mutating`).
            // A settled global's one write replaces the null it held before
            // anything ran ([`settled_globals`]), and releasing a null frees
            // nothing.
            OpKind::GlobalSet { global, .. } => every(!around.settled_globals.contains(global)),
            // Nothing else overwrites a counted slot or gives up a reference:
            // reads, conversions, allocations (which free nothing a live slot
            // holds), checks, and native memory, which holds no counted
            // reference of ours. `Await` and `Yield` never reach ownership:
            // `suspend` splits the block there.
            _ => Self::Nothing,
        }
    }
}

/// What [`borrows_safely`] asks of one block, read once: where each value's
/// last read falls, and how many ops before each position can end a borrow.
struct Windows {
    reads: LastReads,
    /// The last position that reads a value or a view lent from it.
    ///
    /// A view of the value reads it: `NativeStringView` holds no count of its
    /// own, so what reads the view -- the native call it was lent for -- reads
    /// the value, and the borrow must cover it. Counting only the value's own
    /// operands ended the window at the view, and a callback the call ran could
    /// overwrite the slot and free the string while C read it
    /// (tests/interop/native-string-view-lend). Views of a view count too.
    covered: rustc_hash::FxHashMap<ValueId, usize>,
    /// The ops before each position that end every borrow ([`Ends::Every`]).
    ending: Vec<u32>,
    /// ... and the ones that end a borrow unless it is a parameter's field.
    ending_unless_a_field: Vec<u32>,
    /// ... and the stores ([`Ends::Store`]).
    stores: Vec<u32>,
    /// For each value, the stores into it of something else: the stores that
    /// do not end its borrow.
    stores_into: rustc_hash::FxHashMap<ValueId, u32>,
}

impl Windows {
    fn of(
        func: &Func,
        ops: &[ValueId],
        terminator: &super::Terminator,
        around: &Surroundings<'_>,
    ) -> Self {
        let reads = LastReads::of(func, ops, terminator);
        // Backwards, so that a view's own views are folded into it before it
        // is folded into its string: a view comes after what it views.
        let mut covered = reads.last.clone();
        for op in ops.iter().rev() {
            if let OpKind::NativeStringView { string } = func.values[op.0 as usize].kind
                && let Some(&through) = covered.get(op)
            {
                let at = covered.entry(string).or_insert(through);
                *at = (*at).max(through);
            }
        }
        let mut ending = vec![0; ops.len() + 1];
        let mut ending_unless_a_field = vec![0; ops.len() + 1];
        let mut stores = vec![0; ops.len() + 1];
        let mut stores_into: rustc_hash::FxHashMap<ValueId, u32> = rustc_hash::FxHashMap::default();
        for (at, op) in ops.iter().enumerate() {
            let (mut every, mut unless_a_field, mut store) = (0, 0, 0);
            match Ends::of(&func.values[op.0 as usize].kind, around) {
                Ends::Nothing => {}
                Ends::Every => every = 1,
                Ends::UnlessAParameterField => unless_a_field = 1,
                Ends::Store { into, stored } => {
                    store = 1;
                    if stored != into {
                        *stores_into.entry(into).or_default() += 1;
                    }
                }
            }
            ending[at + 1] = ending[at] + every;
            ending_unless_a_field[at + 1] = ending_unless_a_field[at] + unless_a_field;
            stores[at + 1] = stores[at] + store;
        }
        Self {
            reads,
            covered,
            ending,
            ending_unless_a_field,
            stores,
            stores_into,
        }
    }
}

/// Whether `value` is read out of a field of one of this function's parameters.
///
/// The narrow case [`super::keeps_field_borrows`] is safe for. A field is not
/// element storage, so no runtime array helper writes it, and a parameter is
/// held by the caller for the whole call, so no helper's release frees it. A
/// field of anything else -- an element, a value a load borrowed -- could be
/// freed by a removal the helper performs, and keeps its retain.
fn parameter_field(func: &Func, value: ValueId) -> bool {
    matches!(
        func.values[value.0 as usize].kind,
        OpKind::FieldGet { object, .. }
            if matches!(func.values[object.0 as usize].kind, OpKind::Param(_))
    )
}

/// The operands an operation hands to something that could store through them.
///
/// Reading through a reference is not handing it anywhere, which is why the
/// container of a load is absent and the value of a store is present.
pub(in crate::hir) fn escaping_operands(kind: &OpKind) -> Vec<ValueId> {
    match kind {
        OpKind::FieldGet { .. } | OpKind::Length(_) => Vec::new(),
        OpKind::ArrayGet { index, .. } => vec![*index],
        OpKind::FieldSet { value, .. } => vec![*value],
        OpKind::ArraySet { index, value, .. } => vec![*index, *value],
        other => super::verify::operands(other),
    }
}

/// The indices of a value's reference fields, in layout order.
pub(super) fn reference_fields(func: &Func, layouts: &[Layout], value: ValueId) -> Vec<u32> {
    let HirType::Managed(ManagedType::Object(id)) = &func.values[value.0 as usize].ty else {
        return Vec::new();
    };
    let Some(layout) = layouts.iter().find(|layout| layout.types.contains(id)) else {
        return Vec::new();
    };
    layout
        .fields
        .iter()
        .enumerate()
        // A counted handle too: a frame object that ends gives up the objects
        // its fields hold, whichever system counts them.
        .filter(|(_, field)| field.ty.is_counted())
        .filter_map(|(index, _)| u32::try_from(index).ok())
        .collect()
}

#[cfg(test)]
#[path = "../../../codegen/c/src/emit/support/runtime_files.rs"]
mod runtime_files;

#[cfg(test)]
mod tests {
    /// A string's length read before it is appended onto still lets the
    /// function take the string over: the string-limit check measures it
    /// there. The control reads the length after the concatenation took the
    /// string, which keeps it borrowed.
    #[test]
    fn a_length_read_before_the_append_still_gives_the_string_away() {
        use crate::hir::{
            Absent, BinOp, Block, ExactArithmetic, Func, HirType, ManagedType, Op, OpKind, Param,
            ParamShape, Terminator, ValueId, facts::Facts,
        };
        let origin = nts_semantic_schema::Origin::source(nts_diagnostics::Location {
            file: nts_diagnostics::SourceId(0),
            span: nts_diagnostics::Span::new(0, 1),
        });
        let string = HirType::Managed(ManagedType::String);
        let length = HirType::Int {
            bits: 64,
            signed: true,
        };
        let op = |kind, ty| Op {
            kind,
            ty,
            origin: origin.clone(),
        };
        let param = |name: &str| Param {
            name: name.to_owned(),
            ty: string.clone(),
            origin: origin.clone(),
            shape: ParamShape::Ordinary,
            known: Facts::TOP,
            written: None,
        };
        for (measured_after, given) in [(false, true), (true, false)] {
            let values = vec![
                op(OpKind::Param(0), string.clone()),
                op(OpKind::Param(1), string.clone()),
                op(OpKind::Length(ValueId(0)), length.clone()),
                op(
                    OpKind::Binary {
                        op: BinOp::Concat,
                        lhs: ValueId(0),
                        rhs: ValueId(1),
                    },
                    string.clone(),
                ),
            ];
            let ops = if measured_after {
                vec![ValueId(0), ValueId(1), ValueId(3), ValueId(2)]
            } else {
                vec![ValueId(0), ValueId(1), ValueId(2), ValueId(3)]
            };
            let func = Func {
                name: "add".to_owned(),
                params: vec![param("out"), param("piece")],
                return_type: string.clone(),
                written_return: None,
                validation: None,
                written_return_elements: Vec::new(),
                result_absent: Absent::Impossible,
                values,
                blocks: vec![Block {
                    params: Vec::new(),
                    ops,
                    terminator: Terminator::Return(Some(ValueId(3))),
                }],
                origin: origin.clone(),
                exported: false,
                raises: false,
                initializes_receiver: false,
                abstract_declaration: false,
                async_result: None,
                frame: None,
                obligations: Vec::new(),
                exact: ExactArithmetic::default(),
            };
            let reachable = super::super::verify::reachable_blocks(&func);
            assert_eq!(
                super::gives_away(
                    &func,
                    &reachable,
                    ValueId(0),
                    &rustc_hash::FxHashMap::default()
                ),
                given,
                "length read after the append: {measured_after}"
            );
        }
    }

    #[test]
    fn a_sole_arrival_moves_a_dead_local_into_a_store() {
        let (mut program, crossing) = edge_store(EdgeStore::LastUse);
        assert!(!crossing);
        let counts = crate::hir::rc::insert(&mut program).expect("counted store");
        assert_eq!((counts.retains, counts.releases), (0, 1));
    }

    #[test]
    fn a_sole_arrival_borrows_a_local_read_after_the_edge() {
        let (mut program, crossing) = edge_store(EdgeStore::ReadAfter);
        assert!(crossing);
        let counts = crate::hir::rc::insert(&mut program).expect("counted store");
        assert_eq!((counts.retains, counts.releases), (1, 2));
    }

    #[test]
    fn a_sole_arrival_borrows_a_caller_argument() {
        let (mut program, crossing) = edge_store(EdgeStore::Caller);
        assert!(crossing);
        let counts = crate::hir::rc::insert(&mut program).expect("counted store");
        assert_eq!((counts.retains, counts.releases), (1, 1));
    }

    #[test]
    fn a_sole_arrival_borrows_a_local_needed_on_the_next_iteration() {
        let (mut program, crossing) = edge_store(EdgeStore::Loop);
        assert!(crossing);
        let counts = crate::hir::rc::insert(&mut program).expect("counted store");
        assert_eq!((counts.retains, counts.releases), (1, 2));
    }

    #[derive(Clone, Copy)]
    enum EdgeStore {
        LastUse,
        ReadAfter,
        Caller,
        Loop,
    }

    fn edge_store(kind: EdgeStore) -> (super::Program, bool) {
        let program = edge_store_program(kind);
        let borrow = ownership_at(&program, super::ValueId(4)) == super::Ownership::Borrowed;
        (program, borrow)
    }

    fn ownership_at(program: &super::Program, value: super::ValueId) -> super::Ownership {
        let func = &program.funcs[0];
        let summaries = super::summarize(program, &program.layouts);
        let mut live = super::liveness::analyze(func).expect("liveness");
        super::analyze(
            func,
            &program.layouts,
            &summaries,
            &super::taken_slots::Quiet::default(),
            &mut live,
        )
        .of(value)
    }

    #[test]
    fn an_owning_use_moves_through_single_reader_renames() {
        use crate::hir::{Absent, HirType, Op, OpKind, Terminator, ValueId};

        for (read_original, read_intermediate) in [(false, false), (true, false), (false, true)] {
            let mut program = edge_store_program(EdgeStore::LastUse);
            let func = &mut program.funcs[0];
            let original = ValueId(2);
            let erased = ValueId(4);
            let store = ValueId(5);
            let read = ValueId(6);
            let unpacked = ValueId(7);
            let tag = ValueId(8);
            let string = func.value(original).ty.clone();
            let word = func.value(read).ty.clone();
            func.values[erased.0 as usize].kind = OpKind::Erase {
                value: original,
                absent: Absent::Impossible,
                slots: Absent::Impossible,
            };
            func.values[erased.0 as usize].ty = HirType::Erased;
            func.values.extend([
                Op {
                    kind: OpKind::unerase(erased),
                    ty: string,
                    origin: func.origin.clone(),
                },
                Op {
                    kind: OpKind::TagOf { value: erased },
                    ty: word,
                    origin: func.origin.clone(),
                },
            ]);
            let OpKind::ArraySet { value, .. } = &mut func.values[store.0 as usize].kind else {
                panic!("array store");
            };
            *value = unpacked;
            func.blocks.truncate(1);
            let entry = &mut func.blocks[0];
            entry.ops.push(erased);
            if read_intermediate {
                entry.ops.push(tag);
            }
            entry.ops.extend([unpacked, store]);
            if read_original {
                entry.ops.push(read);
            }
            entry.terminator = Terminator::Return(read_original.then_some(read));
            if read_original {
                func.return_type = func.value(read).ty.clone();
            }
            let control = read_original || read_intermediate;
            let expected = if control {
                super::Ownership::Borrowed
            } else {
                super::Ownership::Copied
            };
            assert_eq!(ownership_at(&program, erased), expected);
            let counts = crate::hir::rc::insert(&mut program).expect("counted renames");
            assert_eq!(
                (counts.retains, counts.releases),
                if control { (1, 2) } else { (0, 1) }
            );
        }
    }

    fn edge_store_program(kind: EdgeStore) -> super::Program {
        use crate::hir::{Absent, Callee, HirType, ManagedType, Op, OpKind, Param, ParamShape};
        use crate::hir::{ValueId, facts};

        let mut func = super::liveness::tests::joining();
        let origin = func.origin.clone();
        let string = HirType::Managed(ManagedType::String);
        let array = HirType::Managed(ManagedType::Array(Box::new(string.clone())));
        let caller = matches!(kind, EdgeStore::Caller);
        let looped = matches!(kind, EdgeStore::Loop);
        let read_after = matches!(kind, EdgeStore::ReadAfter);
        let source = if caller {
            string.clone()
        } else {
            HirType::NUMBER
        };
        let parameter = |name: &str, ty| Param {
            name: name.to_owned(),
            ty,
            origin: origin.clone(),
            shape: ParamShape::Ordinary,
            known: facts::Facts::TOP,
            written: None,
        };
        let op = |kind, ty| Op {
            kind,
            ty,
            origin: origin.clone(),
        };
        let unsigned = HirType::Int {
            signed: false,
            bits: 32,
        };
        let destination = ValueId(0);
        let input = ValueId(1);
        let local = ValueId(2);
        let index = ValueId(3);
        let arrival = ValueId(4);
        let store = ValueId(5);
        let read = ValueId(6);
        let condition = ValueId(7);
        let arg = if caller { input } else { local };
        func.params = vec![
            parameter("destination", array.clone()),
            parameter("input", source.clone()),
        ];
        if looped {
            func.params.push(parameter("again", HirType::Bool));
        }
        func.return_type = if read_after {
            unsigned.clone()
        } else {
            HirType::Void
        };
        func.result_absent = Absent::Impossible;
        func.values = vec![
            op(OpKind::Param(0), array),
            op(OpKind::Param(1), source),
            op(
                OpKind::Call {
                    callee: Callee::External("nts_number_to_string".to_owned()),
                    args: vec![input],
                    frame: None,
                },
                string.clone(),
            ),
            op(OpKind::ConstInt(0), unsigned.clone()),
            op(OpKind::BlockParam(0), string),
            op(
                OpKind::ArraySet {
                    array: destination,
                    index,
                    value: arrival,
                    checked: false,
                },
                HirType::Void,
            ),
            op(OpKind::Length(arg), unsigned),
        ];
        let mut entry = vec![destination, input, index];
        if !caller {
            entry.push(local);
        }
        if looped {
            func.values.push(op(OpKind::Param(2), HirType::Bool));
            entry.push(condition);
        }
        func.blocks = edge_store_blocks(kind, entry, arg, arrival, store, read, condition);
        super::Program {
            funcs: vec![func],
            ..super::Program::default()
        }
    }

    fn edge_store_blocks(
        kind: EdgeStore,
        entry: Vec<crate::hir::ValueId>,
        arg: crate::hir::ValueId,
        arrival: crate::hir::ValueId,
        store: crate::hir::ValueId,
        read: crate::hir::ValueId,
        condition: crate::hir::ValueId,
    ) -> Vec<crate::hir::Block> {
        use crate::hir::{Block, BlockId, Terminator};

        let looped = matches!(kind, EdgeStore::Loop);
        let read_after = matches!(kind, EdgeStore::ReadAfter);
        let after = Block {
            params: vec![arrival],
            ops: if read_after {
                vec![store, read]
            } else {
                vec![store]
            },
            terminator: if looped {
                Terminator::Jump {
                    target: BlockId(1),
                    args: vec![],
                }
            } else {
                Terminator::Return(read_after.then_some(read))
            },
        };
        if looped {
            vec![
                Block {
                    params: vec![],
                    ops: entry,
                    terminator: Terminator::Jump {
                        target: BlockId(1),
                        args: vec![],
                    },
                },
                Block {
                    params: vec![],
                    ops: vec![],
                    terminator: Terminator::Branch {
                        cond: condition,
                        then_target: BlockId(2),
                        then_args: vec![arg],
                        else_target: BlockId(3),
                        else_args: vec![],
                    },
                },
                after,
                Block {
                    params: vec![],
                    ops: vec![],
                    terminator: Terminator::Return(None),
                },
            ]
        } else {
            vec![
                Block {
                    params: vec![],
                    ops: entry,
                    terminator: Terminator::Jump {
                        target: BlockId(1),
                        args: vec![arg],
                    },
                },
                after,
            ]
        }
    }

    fn stopped_summary_program() -> super::Program {
        use crate::hir::{Absent, Field, Param, ParamShape, refused};
        use nts_diagnostics::{Location, SourceId, Span};
        use nts_semantic_schema::{Origin, TypeId};

        let origin = Origin::source(Location {
            file: SourceId(0),
            span: Span::new(0, 1),
        });
        let receiver = super::HirType::Managed(super::ManagedType::Object(TypeId(1)));
        let string = super::HirType::Managed(super::ManagedType::String);
        let mut inert = super::Func {
            name: "inert".to_owned(),
            params: vec![Param {
                name: "this".to_owned(),
                ty: receiver.clone(),
                origin: origin.clone(),
                shape: ParamShape::Ordinary,
                known: crate::hir::facts::Facts::TOP,
                written: None,
            }],
            return_type: super::HirType::Void,
            written_return: None,
            validation: None,
            written_return_elements: Vec::new(),
            result_absent: Absent::Impossible,
            values: vec![crate::hir::Op {
                kind: super::OpKind::Param(0),
                ty: receiver,
                origin: origin.clone(),
            }],
            blocks: Vec::new(),
            origin: origin.clone(),
            exported: false,
            raises: false,
            initializes_receiver: false,
            abstract_declaration: false,
            async_result: None,
            frame: None,
            obligations: Vec::new(),
            exact: rustc_hash::FxHashMap::default(),
        };
        let block = refused::stop(&mut inert, "summary guard".to_owned(), &origin);
        inert.blocks.push(block);
        let mut writes = inert.clone();
        writes.name = "writes".to_owned();
        let store = super::ValueId(u32::try_from(writes.values.len()).expect("four values"));
        writes.values.push(crate::hir::Op {
            kind: super::OpKind::FieldSet {
                object: super::ValueId(0),
                field: 0,
                value: super::ValueId(1),
            },
            ty: super::HirType::Void,
            origin,
        });
        writes.blocks[0].ops.insert(1, store);
        super::Program {
            funcs: vec![inert, writes],
            layouts: vec![super::Layout {
                types: vec![TypeId(1)],
                name: "Receiver".to_owned(),
                fields: vec![Field {
                    name: "value".to_owned().into(),
                    ty: string,
                    readonly: false,
                    declared_by: None,
                    written: None,
                }],
                methods: [(0, "inert".to_owned()), (1, "writes".to_owned())].into(),
                interfaces: Vec::new(),
                base: None,
            }],
            ..super::Program::default()
        }
    }

    fn entry_slot_facts(func: &super::Func, layouts: &[super::Layout]) -> Vec<super::Fresh> {
        super::freshness(
            func,
            layouts,
            &rustc_hash::FxHashSet::default(),
            &rustc_hash::FxHashSet::default(),
            &super::slots::Returned::default(),
            &super::slots::Inputs::of(
                func,
                layouts,
                &[],
                &super::Program {
                    layouts: layouts.to_vec(),
                    ..super::Program::default()
                }
                .foreign_releases(),
            ),
        )
        .entering
    }

    #[test]
    fn freshness_waits_for_a_written_predecessor_beyond_1024_blocks() {
        use crate::hir::{Block, HirType, Op, OpKind, Param, Terminator, ValueId};
        for count in [8, 1100] {
            let mut program = stopped_summary_program();
            let layouts = program.layouts.clone();
            let func = &mut program.funcs[0];
            func.initializes_receiver = true;
            func.values.truncate(1);
            func.params.push(Param {
                name: "branch".into(),
                ty: HirType::Bool,
                origin: func.origin.clone(),
                known: crate::hir::facts::Facts::TOP,
                written: None,
                shape: crate::hir::ParamShape::Ordinary,
            });
            let origin = func.origin.clone();
            func.values.extend([
                Op {
                    kind: OpKind::Param(1),
                    ty: HirType::Bool,
                    origin: origin.clone(),
                },
                Op {
                    kind: OpKind::ConstString("written".into()),
                    ty: HirType::Managed(super::ManagedType::String),
                    origin: origin.clone(),
                },
                Op {
                    kind: OpKind::FieldSet {
                        object: ValueId(0),
                        field: 0,
                        value: ValueId(2),
                    },
                    ty: HirType::Void,
                    origin: origin.clone(),
                },
                Op {
                    kind: OpKind::FieldSet {
                        object: ValueId(0),
                        field: 0,
                        value: ValueId(2),
                    },
                    ty: HirType::Void,
                    origin,
                },
            ]);
            let id = |at| super::BlockId(u32::try_from(at).expect("small graph"));
            func.blocks = (0..=count)
                .map(|at| Block {
                    params: Vec::new(),
                    ops: match at {
                        0 => vec![ValueId(0), ValueId(1), ValueId(2)],
                        1 => vec![ValueId(4)],
                        n if n == count => vec![ValueId(3)],
                        _ => Vec::new(),
                    },
                    terminator: match at {
                        0 => Terminator::Branch {
                            cond: ValueId(1),
                            then_target: id(1),
                            then_args: Vec::new(),
                            else_target: id(count),
                            else_args: Vec::new(),
                        },
                        1 => Terminator::Return(None),
                        _ => Terminator::Jump {
                            target: id(at - 1),
                            args: Vec::new(),
                        },
                    },
                })
                .collect();
            let facts = entry_slot_facts(func, &layouts);
            assert!(
                !facts[1].initializing(func, &func.values[4].kind),
                "late written path, {count} blocks"
            );
            // One difference: the long path no longer writes the slot.
            func.blocks[count].ops.clear();
            let facts = entry_slot_facts(func, &layouts);
            assert!(
                facts[1].initializing(func, &func.values[4].kind),
                "untouched control, {count} blocks"
            );
        }
    }

    /// A program of one `const` string global and the functions given, each a
    /// name and its blocks over two values: the string, and its store.
    fn writing_program(funcs: &[(&str, Vec<crate::hir::Block>)]) -> super::Program {
        use crate::hir::{Absent, Global, Op};
        use nts_diagnostics::{Location, SourceId, Span};
        use nts_semantic_schema::Origin;

        let origin = Origin::source(Location {
            file: SourceId(0),
            span: Span::new(0, 1),
        });
        let string = super::HirType::Managed(super::ManagedType::String);
        let func = |name: &str, blocks: Vec<crate::hir::Block>| super::Func {
            name: name.to_owned(),
            params: Vec::new(),
            return_type: super::HirType::Void,
            written_return: None,
            validation: None,
            written_return_elements: Vec::new(),
            result_absent: Absent::Impossible,
            values: vec![
                Op {
                    kind: super::OpKind::ConstString("held".into()),
                    ty: string.clone(),
                    origin: origin.clone(),
                },
                Op {
                    kind: super::OpKind::GlobalSet {
                        global: 0,
                        value: super::ValueId(0),
                    },
                    ty: super::HirType::Void,
                    origin: origin.clone(),
                },
            ],
            blocks,
            origin: origin.clone(),
            exported: false,
            raises: false,
            initializes_receiver: false,
            abstract_declaration: false,
            async_result: None,
            frame: None,
            obligations: Vec::new(),
            exact: rustc_hash::FxHashMap::default(),
        };
        super::Program {
            funcs: funcs
                .iter()
                .map(|(name, blocks)| func(name, blocks.clone()))
                .collect(),
            globals: vec![Global {
                name: "WORDS".to_owned(),
                ty: string.clone(),
                written: None,
                constant: true,
                initial: 0.0,
                exported: false,
                deferred: true,
                origin: origin.clone(),
            }],
            ..super::Program::default()
        }
    }

    /// A `const` global is settled only where its one write runs once: in
    /// module evaluation, and not inside a loop there. Lowering binds a
    /// block's `const` locally, so no program has the loop yet; this holds
    /// the line for one that does.
    #[test]
    fn a_const_global_is_settled_only_where_its_write_runs_once() {
        use crate::hir::{Block, Terminator};
        let stores = || Block {
            params: Vec::new(),
            ops: vec![super::ValueId(0), super::ValueId(1)],
            terminator: Terminator::Return(None),
        };
        let init = crate::hir::lower::MODULE_INIT;
        let once = writing_program(&[(init, vec![stores()])]);
        assert!(
            super::settled_globals(&once).contains(&0),
            "one write, run once"
        );

        let looping = writing_program(&[(
            init,
            vec![Block {
                terminator: Terminator::Jump {
                    target: super::BlockId(0),
                    args: Vec::new(),
                },
                ..stores()
            }],
        )]);
        assert!(
            !super::settled_globals(&looping).contains(&0),
            "a write inside a loop releases what the last run stored"
        );

        let elsewhere = writing_program(&[(init, Vec::new()), ("elsewhere", vec![stores()])]);
        assert!(
            !super::settled_globals(&elsewhere).contains(&0),
            "a write outside module evaluation can run any number of times"
        );

        let mut constant = once.clone();
        constant.globals[0].constant = false;
        assert!(
            !super::settled_globals(&constant).contains(&0),
            "a `let` is not"
        );
    }

    /// A load of a global read after a store to it holds a reference of its
    /// own: the store gives up what the global held, which is what the load
    /// read. `evaluated = ""` between `order = evaluated` and the read of
    /// `order` freed the string it read (`a-module-string-read-after-its-reset`).
    /// Nothing reads the global between the two, so the load takes the
    /// reference the store would have released. A settled global's one write
    /// replaces a null and ends nothing.
    #[test]
    fn a_store_to_a_global_ends_a_borrow_read_out_of_it() {
        use crate::hir::{Block, HirType, Op, OpKind, Terminator, ValueId};
        let reading = |constant: bool| {
            let block = Block {
                params: Vec::new(),
                ops: [2, 0, 1, 3, 4].map(ValueId).to_vec(),
                terminator: Terminator::Return(None),
            };
            let mut program = writing_program(&[(crate::hir::lower::MODULE_INIT, vec![block])]);
            program.globals[0].constant = constant;
            let func = &mut program.funcs[0];
            let origin = func.origin.clone();
            let string = func.value(ValueId(0)).ty.clone();
            func.values.extend([
                Op {
                    kind: OpKind::GlobalGet(0),
                    ty: string,
                    origin: origin.clone(),
                },
                Op {
                    kind: OpKind::ConstInt(0),
                    ty: HirType::Int {
                        bits: 32,
                        signed: true,
                    },
                    origin: origin.clone(),
                },
                Op {
                    kind: OpKind::StringUnitAt {
                        string: ValueId(2),
                        index: ValueId(3),
                        checked: false,
                    },
                    ty: HirType::Float { bits: 64 },
                    origin,
                },
            ]);
            ownership_at(&program, ValueId(2))
        };
        assert_eq!(
            reading(false),
            super::Ownership::Taken,
            "the store gives the global's reference to the load"
        );
        assert_eq!(
            reading(true),
            super::Ownership::Borrowed,
            "a settled global's one write releases a null"
        );
    }

    /// `text = text + piece` on a module `let` takes the binding's reference
    /// into the append and stores the result back with nothing to give up, as
    /// a local is moved (`a-module-binding-append-is-taken`). The control puts
    /// a call between the load and the store to a function that writes the
    /// binding: JavaScript has read the old value, the callee's store gives it
    /// up, so the load keeps a reference of its own and the append copies.
    #[test]
    fn an_append_to_a_module_binding_takes_its_reference() {
        use crate::hir::{BinOp, Block, Callee, HirType, Op, OpKind, Terminator, ValueId};
        let appending = |call_writer: bool| {
            let ops = if call_writer {
                [0, 2, 5, 3, 1].map(ValueId).to_vec()
            } else {
                [0, 2, 3, 1].map(ValueId).to_vec()
            };
            let append = Block {
                params: Vec::new(),
                ops,
                terminator: Terminator::Return(None),
            };
            let writes = Block {
                params: Vec::new(),
                ops: [0, 1].map(ValueId).to_vec(),
                terminator: Terminator::Return(None),
            };
            let mut program =
                writing_program(&[("append", vec![append]), ("writer", vec![writes])]);
            program.globals[0].constant = false;
            let func = &mut program.funcs[0];
            let origin = func.origin.clone();
            let string = func.value(ValueId(0)).ty.clone();
            func.values[1].kind = OpKind::GlobalSet {
                global: 0,
                value: ValueId(3),
            };
            func.values.extend([
                Op {
                    kind: OpKind::GlobalGet(0),
                    ty: string.clone(),
                    origin: origin.clone(),
                },
                Op {
                    kind: OpKind::Binary {
                        op: BinOp::Concat,
                        lhs: ValueId(2),
                        rhs: ValueId(0),
                    },
                    ty: string,
                    origin: origin.clone(),
                },
                Op {
                    kind: OpKind::ConstInt(0),
                    ty: HirType::Int {
                        bits: 32,
                        signed: true,
                    },
                    origin: origin.clone(),
                },
                Op {
                    kind: OpKind::Call {
                        callee: Callee::Direct("writer".to_owned()),
                        args: Vec::new(),
                        frame: None,
                    },
                    ty: HirType::Void,
                    origin,
                },
            ]);
            let taken = ownership_at(&program, ValueId(2));
            let counts = crate::hir::rc::insert(&mut program).expect("counted append");
            (taken, counts.retains, counts.releases)
        };
        let (taken, retains, _) = appending(false);
        assert_eq!(taken, super::Ownership::Taken, "the load takes the binding");
        assert_eq!(retains, 0, "nothing is retained to append");
        let (copied, retains, _) = appending(true);
        assert_ne!(
            copied,
            super::Ownership::Taken,
            "a writer between keeps the binding's"
        );
        assert!(retains > 0, "the load holds a reference of its own");
    }

    /// Every op that gives up a reference or overwrites a counted slot ends a
    /// block-local borrow; the ones that do neither end none.
    #[test]
    fn releases_and_slot_writes_end_a_block_local_borrow() {
        use crate::hir::{Block, OpKind, Terminator, ValueId};
        let empty = Block {
            params: Vec::new(),
            ops: Vec::new(),
            terminator: Terminator::Return(None),
        };
        let program = writing_program(&[("f", vec![empty])]);
        let summaries = super::summarize(&program, &program.layouts);
        let live = super::liveness::analyze(&program.funcs[0]).expect("liveness");
        let settled: rustc_hash::FxHashSet<u32> = [1].into_iter().collect();
        let around = super::Surroundings {
            live: &live,
            mutates: &summaries.mutates,
            mutating_slots: &summaries.mutating_slots,
            foreign_counts: summaries.foreign_counts,
            exit: summaries.exit,
            settled_globals: &settled,
        };
        let ends = |kind: OpKind| super::Ends::of(&kind, &around);
        let (object, value) = (ValueId(0), ValueId(1));
        assert!(matches!(
            ends(OpKind::GlobalSet { global: 0, value }),
            super::Ends::Every
        ));
        assert!(matches!(
            ends(OpKind::GlobalSet { global: 1, value }),
            super::Ends::Nothing
        ));
        assert!(matches!(ends(OpKind::Release(object)), super::Ends::Every));
        assert!(matches!(
            ends(OpKind::OpenFieldSet {
                object,
                arms: Vec::new(),
                value,
            }),
            super::Ends::Store { into, stored } if into == object && stored == value
        ));
        assert!(matches!(ends(OpKind::Retain(object)), super::Ends::Nothing));
        assert!(matches!(ends(OpKind::GlobalGet(0)), super::Ends::Nothing));
    }

    #[test]
    fn an_inert_stop_borrows_but_a_store_before_a_stop_still_mutates() {
        let program = stopped_summary_program();
        crate::hir::verify::verify(&program).expect("the summary controls are valid HIR");
        let summaries = super::summarize(&program, &program.layouts);
        assert!(summaries.mutates.contains("writes"));
        assert!(summaries.mutating_slots.contains(&1));
        assert!(!summaries.mutates.contains("inert"));
        assert!(!summaries.mutating_slots.contains(&0));
        assert!(summaries.consumes("inert").is_none());
        assert!(!summaries.hands_back("inert"));
        let inert = &program.funcs[0];
        let mut live = super::liveness::analyze(inert).expect("complete liveness");
        let ownership = super::analyze(
            inert,
            &program.layouts,
            &summaries,
            &super::taken_slots::Quiet::default(),
            &mut live,
        );
        // The unused Param is outside executable block ops, so its local map
        // needs no ownership at all. The borrowed calling convention is the
        // consumes(None) assertion above; neither side takes a reference.
        assert_eq!(ownership.of(super::ValueId(0)), super::Ownership::Unowned);
    }

    /// A store a function's blocks no longer hold, and a store into an
    /// object the function allocated, overwrite no slot a caller's borrow was
    /// read from. The first is a `#into` variant's copy of its original's
    /// refusal throw; the second is the `RangeError` a live throw builds.
    #[test]
    fn a_dead_store_or_one_into_a_fresh_object_does_not_mutate() {
        let mut program = stopped_summary_program();
        let writes = program.funcs[1].clone();
        let store = writes.blocks[0].ops[1];
        assert!(matches!(
            writes.values[store.0 as usize].kind,
            super::OpKind::FieldSet { .. }
        ));
        let mut dead = writes.clone();
        dead.name = "dead".to_owned();
        dead.blocks[0].ops.remove(1);
        let mut builds = writes.clone();
        builds.name = "builds".to_owned();
        let fresh = super::ValueId(u32::try_from(builds.values.len()).expect("five values"));
        builds.values.push(crate::hir::Op {
            kind: super::OpKind::ObjectNew {
                frame: false,
                region: None,
            },
            ty: builds.values[0].ty.clone(),
            origin: builds.origin.clone(),
        });
        if let super::OpKind::FieldSet { object, .. } = &mut builds.values[store.0 as usize].kind {
            *object = fresh;
        }
        builds.blocks[0].ops.insert(1, fresh);
        program.funcs.extend([dead, builds]);
        crate::hir::verify::verify(&program).expect("the summary controls are valid HIR");
        let summaries = super::summarize(&program, &program.layouts);
        assert!(
            summaries.mutates.contains("writes"),
            "the control still mutates"
        );
        assert!(!summaries.mutates.contains("dead"));
        assert!(!summaries.mutates.contains("builds"));
    }

    fn summary_receiver(id: u32) -> super::HirType {
        super::HirType::Managed(super::ManagedType::Object(crate::hir::TypeId(id)))
    }

    fn summary_reader(
        name: &str,
        receiver: u32,
        values: Vec<(super::OpKind, super::HirType)>,
    ) -> super::Func {
        let mut func = stopped_summary_program().funcs.remove(0);
        func.name = name.to_owned();
        func.params[0].ty = summary_receiver(receiver);
        func.return_type = super::HirType::NUMBER;
        func.values = values
            .into_iter()
            .map(|(kind, ty)| crate::hir::Op {
                kind,
                ty,
                origin: func.origin.clone(),
            })
            .collect();
        let ops: Vec<_> = (0..func.values.len())
            .map(|at| super::ValueId(u32::try_from(at).expect("small summary fixture")))
            .collect();
        let result = *ops.last().expect("the summary fixture has a result");
        func.blocks = vec![crate::hir::Block {
            params: Vec::new(),
            ops,
            terminator: crate::hir::Terminator::Return(Some(result)),
        }];
        func
    }

    fn interface_stop_layouts() -> Vec<crate::hir::Layout> {
        use crate::hir::{Field, Layout, TypeId};

        let field = |name: &str, ty| Field {
            name: name.to_owned().into(),
            ty,
            readonly: false,
            declared_by: None,
            written: None,
        };
        let layout = |id, name: &str, fields, methods, interfaces| Layout {
            types: vec![TypeId(id)],
            name: name.to_owned(),
            fields,
            methods,
            interfaces,
            base: None,
        };
        vec![
            layout(
                1,
                "Face",
                vec![field("level", super::HirType::NUMBER)],
                std::collections::BTreeMap::new(),
                vec![],
            ),
            layout(
                2,
                "Misfit",
                vec![
                    field("extra", super::HirType::NUMBER),
                    field("level", super::HirType::NUMBER),
                ],
                std::collections::BTreeMap::new(),
                vec![TypeId(1)],
            ),
            layout(
                3,
                "Reader",
                vec![field("face", summary_receiver(1))],
                [(0, "read".to_owned()), (1, "write".to_owned())].into(),
                vec![],
            ),
            layout(
                4,
                "Holder",
                vec![field("subject", summary_receiver(3))],
                std::collections::BTreeMap::new(),
                vec![],
            ),
        ]
    }

    fn interface_stop_borrow_program() -> super::Program {
        use crate::hir::{Callee, OpKind, ValueId};

        let get = |object, field| OpKind::FieldGet {
            object: ValueId(object),
            field,
        };
        let read = summary_reader(
            "read",
            3,
            vec![
                (OpKind::Param(0), summary_receiver(3)),
                (get(0, 0), summary_receiver(1)),
                (get(1, 0), super::HirType::NUMBER),
            ],
        );
        let mut write = read.clone();
        write.name = "write".to_owned();
        write.values.push(crate::hir::Op {
            kind: OpKind::ConstFloat(7.0),
            ty: super::HirType::NUMBER,
            origin: write.origin.clone(),
        });
        write.values.push(crate::hir::Op {
            kind: OpKind::FieldSet {
                object: ValueId(1),
                field: 0,
                value: ValueId(3),
            },
            ty: super::HirType::Void,
            origin: write.origin.clone(),
        });
        write.blocks[0].ops.extend([ValueId(3), ValueId(4)]);
        let caller = |name, callee| {
            summary_reader(
                name,
                4,
                vec![
                    (OpKind::Param(0), summary_receiver(4)),
                    (get(0, 0), summary_receiver(3)),
                    (
                        OpKind::Call {
                            callee,
                            args: vec![ValueId(1)],
                            frame: None,
                        },
                        super::HirType::NUMBER,
                    ),
                ],
            )
        };
        let mut funcs = vec![read, write];
        for (name, callee) in [
            ("borrow_direct", Callee::Direct("read".to_owned())),
            ("keep_direct", Callee::Direct("write".to_owned())),
            (
                "borrow_virtual",
                Callee::Virtual {
                    slot: 0,
                    declared: "read".to_owned(),
                },
            ),
            (
                "keep_virtual",
                Callee::Virtual {
                    slot: 1,
                    declared: "write".to_owned(),
                },
            ),
        ] {
            funcs.push(caller(name, callee));
        }
        super::Program {
            funcs,
            layouts: interface_stop_layouts(),
            ..super::Program::default()
        }
    }

    #[test]
    fn an_interface_field_stop_keeps_direct_and_virtual_receivers_borrowed() {
        let mut program = interface_stop_borrow_program();
        crate::hir::verify::verify(&program).expect("the controls start as valid HIR");
        // One guarded read in each callee, and the control's additional store.
        assert_eq!(crate::hir::interface_fields::guard(&mut program), 3);
        crate::hir::verify::verify(&program).expect("the real interface guards verify");
        let summaries = super::summarize(&program, &program.layouts);
        assert!(summaries.mutates.contains("write"));
        assert!(summaries.mutating_slots.contains(&1));
        for (name, want) in [
            ("keep_direct", super::Ownership::Copied),
            ("keep_virtual", super::Ownership::Copied),
            ("borrow_direct", super::Ownership::Borrowed),
            ("borrow_virtual", super::Ownership::Borrowed),
        ] {
            let func = program
                .funcs
                .iter()
                .find(|func| func.name == name)
                .expect("a caller in the summary fixture");
            let mut live = super::liveness::analyze(func).expect("complete liveness");
            let ownership = super::analyze(
                func,
                &program.layouts,
                &summaries,
                &super::taken_slots::Quiet::default(),
                &mut live,
            );
            assert_eq!(ownership.of(super::ValueId(1)), want, "{name}");
        }
        assert!(!summaries.mutates.contains("read"));
        assert!(!summaries.mutating_slots.contains(&0));
    }

    /// Helpers that return a parameter and are rightly not in
    /// [`super::RUNTIME_HANDS_BACK`], each for its reason.
    const NOT_HANDED_BACK: &[(&str, &str)] = &[
        (
            "nts_bigint_digits",
            "returns an address in caller scratch, which holds no managed reference",
        ),
        (
            "nts_str_place",
            "writes into the frame buffer it is given, which holds no count",
        ),
        (
            "nts_str_append",
            "takes its left side's reference (a move) and hands that back",
        ),
        (
            "nts_str_append_char_at",
            "takes its left side's reference (a move) and hands that back, unchanged out of range",
        ),
        (
            "nts_str_append_slice",
            "takes its left side's reference (a move) and hands that back, unchanged for an empty slice",
        ),
        (
            "nts_array_same",
            "the helper the listed array ones return through",
        ),
        (
            "nts_map_same",
            "the helper the listed table ones return through",
        ),
        (
            "nts_array_fill_counted",
            "the body `nts_array_fill_ref` and `_foreign` share, both listed",
        ),
    ];

    /// The runtime's pointer-returning `nts_*` definitions that return one of
    /// their own parameters, directly or through `nts_*_same`, without
    /// retaining it: each hands back what the caller already holds.
    fn handing_back(source: &str) -> Vec<String> {
        let lines: Vec<&str> = source.lines().collect();
        let mut found = Vec::new();
        let mut at = 0;
        while at < lines.len() {
            let line = lines[at];
            let starts = line.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
                && line.contains("nts_")
                && line.contains('(');
            if !starts || line.starts_with("typedef") {
                at += 1;
                continue;
            }
            let mut signature = line.trim().to_owned();
            let mut end = at;
            while !signature.ends_with('{') && !signature.ends_with(';') && end + 1 < lines.len() {
                end += 1;
                signature.push(' ');
                signature.push_str(lines[end].trim());
            }
            at = end + 1;
            let Some(open) = signature.find('(') else {
                continue;
            };
            if !signature.ends_with('{') {
                continue;
            }
            let head = &signature[..open];
            let Some(name) = head
                .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .rfind(|w| w.starts_with("nts_"))
            else {
                continue;
            };
            if !head.contains('*') {
                continue;
            }
            let close = signature.rfind(')').unwrap_or(signature.len());
            let parameters: Vec<&str> = signature[open + 1..close]
                .split(',')
                .filter_map(|p| {
                    p.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                        .rfind(|w| !w.is_empty())
                })
                .filter(|p| *p != "void")
                .collect();
            let mut body = String::new();
            while at < lines.len() && lines[at] != "}" {
                body.push_str(lines[at]);
                body.push('\n');
                at += 1;
            }
            let compact: String = body.chars().filter(|c| !c.is_whitespace()).collect();
            for parameter in parameters {
                let direct = compact.contains(&format!("return{parameter};"));
                let through = ["array", "map"]
                    .iter()
                    .any(|kind| compact.contains(&format!("returnnts_{kind}_same({parameter});")));
                let retained = compact.contains(&format!("nts_retain({parameter}"))
                    || compact.contains(&format!("nts_retain((NtsHeader*){parameter}"));
                if (direct || through) && !retained {
                    found.push(name.to_owned());
                }
            }
        }
        found
    }

    /// Every helper that hands back what it was given is listed, or exempt
    /// with its reason: the caller otherwise counts the result as its own and
    /// releases it once too often. Two did so for as long as releases waited
    /// for their block's end, which put the extra release after every read;
    /// `sort` and `Object.assign` crashed the day releases moved to the last
    /// use. Reading the runtime is what finds the next one on the day it lands.
    #[test]
    fn every_helper_that_hands_back_an_argument_is_listed() {
        let source = include_str!("../../../../runtime/c/nts_runtime.c");
        let found: Vec<_> = std::iter::once(source)
            .chain(
                super::runtime_files::TOPICS
                    .iter()
                    .map(|&(_, source)| source),
            )
            .flat_map(handing_back)
            .collect();
        assert!(
            found.iter().any(|name| name == "nts_array_sort_str"),
            "the scan finds nothing: {found:?}"
        );
        let unlisted: Vec<&String> = found
            .iter()
            .filter(|name| !super::RUNTIME_HANDS_BACK.contains(&name.as_str()))
            .filter(|name| !NOT_HANDED_BACK.iter().any(|(exempt, _)| exempt == name))
            .collect();
        assert!(
            unlisted.is_empty(),
            "these return an argument unretained and are not in RUNTIME_HANDS_BACK: {unlisted:?}"
        );
    }

    /// What `runtime/c`'s own sources define, by `c_source::definitions`.
    fn runtime_definitions() -> std::collections::BTreeSet<String> {
        let runtime = crate::repo_input::directory("runtime/c");
        let mut defined = std::collections::BTreeSet::new();
        for entry in std::fs::read_dir(runtime.as_path()).expect("the runtime's sources") {
            let path = entry.expect("a runtime directory entry").path();
            if path
                .extension()
                .is_some_and(|kind| kind == "c" || kind == "h")
            {
                let source = std::fs::read_to_string(&path).expect("a runtime source");
                defined.extend(crate::c_source::definitions(&source));
            }
        }
        defined
    }

    /// The scan over the runtime itself: a helper a macro generates
    /// (`nts_dataview_get_uint8`), one a function-like macro is
    /// (`nts_storage_alloc`), one returning a function pointer
    /// (`nts_closure_notify`) and one written out are found; a value an
    /// object-like macro names (`nts_string_refused`) is not.
    #[test]
    fn the_runtime_scan_finds_generated_helpers_and_no_values() {
        let defined = runtime_definitions();
        for name in [
            "nts_closure_notify",
            "nts_dataview_get_uint8",
            "nts_storage_alloc",
            "nts_uncaught",
        ] {
            assert!(defined.contains(name), "{name} is defined in runtime/c");
        }
        assert!(
            !defined.contains("nts_string_refused"),
            "an object-like macro names no function"
        );
    }

    /// The definition scan reads every shape the runtime defines a helper in,
    /// and nothing that is not one: an attribute or `_Noreturn` before the
    /// name, the result type on the line above, a function pointer as the
    /// result (once or nested), a name in parentheses, a function-like macro,
    /// and a definition a macro generates by pasting; not an object-like
    /// macro, a declaration, a call, or a table of function pointers.
    #[test]
    fn the_definition_scan_reads_every_shape_a_helper_is_defined_in() {
        let source = r"
#define value_alias NTS_PASTE(value_, 1)
#define call_like(bytes) malloc(bytes)
#define spaced (x)
#define MAKE_GET(NAME, TYPE) \
  double get_##NAME(const void *at) { return (double)*(const TYPE *)at; }
#define MAKE_BOTH(NAME) MAKE_GET(NAME##_a, int) MAKE_GET(NAME##_b, int)
extern const int value_alias;
int declared(int x);
__attribute__((always_inline)) char *inlined(char *a) { return declared(1) ? a : 0; }
_Noreturn void stops(int code) { for (;;) {} }
void (*notifier(void))(void *) { return 0; }
int (*(*deeper(int x))(void))(char) { return 0; }
int (plain)(int x) { return x; }
static void (*const handlers[])(void *) = { 0 };
char *
split(char *a) {
  return a;
}
MAKE_GET(uint8, unsigned char)
MAKE_BOTH(pair)
";
        let found: Vec<String> = crate::c_source::definitions(source).into_iter().collect();
        assert_eq!(
            found,
            [
                "MAKE_BOTH",
                "MAKE_GET",
                "call_like",
                "deeper",
                "get_pair_a",
                "get_pair_b",
                "get_uint8",
                "inlined",
                "notifier",
                "plain",
                "split",
                "stops",
            ]
        );
    }

    /// Every runtime helper a table here names is defined in `runtime/c`. A
    /// row naming nothing fails no other check: it stays an ownership contract
    /// a later function of the same name would get unreviewed, as
    /// `nts_resize_private_string` and `nts_str_reserve` stayed exempt here
    /// after the runtime stopped defining them.
    #[test]
    fn every_runtime_helper_a_table_names_is_defined() {
        let defined = runtime_definitions();
        let tables: [(&str, Vec<&str>); 6] = [
            ("RUNTIME_HANDS_BACK", super::RUNTIME_HANDS_BACK.to_vec()),
            ("RUNTIME_LENDS_A_SLOT", super::RUNTIME_LENDS_A_SLOT.to_vec()),
            (
                "RUNTIME_CONSUMES",
                super::RUNTIME_CONSUMES
                    .iter()
                    .map(|&(name, _)| name)
                    .collect(),
            ),
            (
                "NON_CONSUMING_TWINS (consuming)",
                super::NON_CONSUMING_TWINS
                    .iter()
                    .map(|&(name, _)| name)
                    .collect(),
            ),
            (
                "NON_CONSUMING_TWINS (twin)",
                super::NON_CONSUMING_TWINS
                    .iter()
                    .map(|&(_, twin)| twin)
                    .collect(),
            ),
            (
                "NOT_HANDED_BACK",
                NOT_HANDED_BACK.iter().map(|&(name, _)| name).collect(),
            ),
        ];
        let missing: Vec<String> = tables
            .iter()
            .flat_map(|(table, names)| {
                names
                    .iter()
                    .filter(|name| !defined.contains(**name))
                    .map(move |name| format!("{table}: {name}"))
            })
            .collect();
        assert!(
            missing.is_empty(),
            "rows naming a function runtime/c does not define:\n{}",
            missing.join("\n")
        );
    }

    /// A table operation can end borrows when it calls foreign code.
    #[test]
    fn a_table_operation_ends_no_borrow_unless_it_can_run_foreign_code() {
        use super::{Exit, HelperEffect};
        use crate::hir::{Callee, OpKind};
        let effect = |name: &str, foreign| {
            let call = OpKind::Call {
                callee: Callee::External(name.to_owned()),
                args: Vec::new(),
                frame: None,
            };
            HelperEffect::of(&call, name, Exit::Unknown, foreign)
        };
        for name in crate::hir::runtime::WRITES_ONLY_ITS_TABLE {
            assert!(
                effect(name, false) == HelperEffect::Nothing,
                "{name} writes only its table"
            );
            assert!(
                effect(name, true) == HelperEffect::Every,
                "{name} may release a foreign handle, whose code can write any slot"
            );
        }
        for name in [
            "nts_map_get",
            "nts_map_has",
            crate::hir::tables::GET_F64,
            crate::hir::tables::ENTRY_GET_F64,
        ] {
            assert!(effect(name, false) == HelperEffect::Nothing, "{name}");
            assert!(effect(name, true) == HelperEffect::Every, "{name}");
        }
        for foreign in [false, true] {
            assert!(effect("nts_table_membership", foreign) == HelperEffect::Nothing);
            assert!(effect("nts_array_splice", foreign) == HelperEffect::Elements);
            assert!(effect("nts_array_extend_foreign", foreign) == HelperEffect::Every);
            assert!(effect("nts_map_extend", foreign) == HelperEffect::Every);
        }
    }

    /// A program names a counted foreign handle only through a value of its
    /// type; one with none holds none.
    #[test]
    fn a_counted_foreign_value_anywhere_is_what_makes_a_release_foreign() {
        let mut program = stopped_summary_program();
        assert!(!super::holds_foreign_counts(&program));
        let origin = program.funcs[1].origin.clone();
        program.funcs[1].values.push(crate::hir::Op {
            kind: super::OpKind::ConstNull,
            ty: super::HirType::NativePointer(crate::hir::native::Pointee::Opaque(
                crate::hir::native::Handle {
                    tag: "ReentrantObject".into(),
                    ancestors: Vec::new(),
                    family: crate::hir::native::Family::GObject,
                    interface: false,
                    spelling: crate::hir::native::Spelling::Tag,
                },
            )),
            origin,
        });
        assert!(super::holds_foreign_counts(&program));
        let layouts = program.layouts.clone();
        assert!(super::summarize(&program, &layouts).foreign_counts);
        let value = program.funcs[1]
            .values
            .last_mut()
            .expect("the handle just added");
        value.ty = super::HirType::PossiblyUndefined(Box::new(value.ty.clone()));
        assert!(super::holds_foreign_counts(&program));
    }

    fn handle(tag: &str) -> crate::hir::HirType {
        crate::hir::HirType::NativePointer(crate::hir::native::Pointee::Opaque(
            crate::hir::native::Handle {
                tag: tag.to_owned(),
                ancestors: vec!["GObject".to_owned()],
                family: crate::hir::native::Family::GObject,
                interface: false,
                spelling: crate::hir::native::Spelling::Tag,
            },
        ))
    }

    /// `f(c) { b0: br c, b1, b2 } b1: unreachable  b2: { %1 = handle; %2 =
    /// convert %1; br c, b1, b3 } b3: return`: a handle made after a shared
    /// throwing exit (`b1`, a function's string-length throw) reaches it
    /// without dominating it. With `through_param`, the edge from `b2` hands
    /// the view `%2` to `b1`'s parameter, so the exit receives a name of the
    /// handle.
    fn after_a_shared_exit(through_param: bool) -> crate::hir::Func {
        use crate::hir::{
            Absent, Block, BlockId, ExactArithmetic, Func, HirType, Op, OpKind, Param, ParamShape,
            Terminator, ValueId, facts::Facts,
        };
        let origin = nts_semantic_schema::Origin::source(nts_diagnostics::Location {
            file: nts_diagnostics::SourceId(0),
            span: nts_diagnostics::Span::new(0, 1),
        });
        let op = |kind, ty| Op {
            kind,
            ty,
            origin: origin.clone(),
        };
        let mut values = vec![
            op(OpKind::Param(0), HirType::Bool),
            op(OpKind::ConstNull, handle("GInputStream")),
            op(OpKind::Convert(ValueId(1)), handle("GMemoryInputStream")),
        ];
        let (exit_params, from_entry, from_handle, entry_ops) = if through_param {
            values.push(op(OpKind::BlockParam(0), handle("GMemoryInputStream")));
            values.push(op(OpKind::ConstNull, handle("GMemoryInputStream")));
            let names = |at| vec![ValueId(at)];
            (names(3), names(4), names(2), vec![ValueId(0), ValueId(4)])
        } else {
            (Vec::new(), Vec::new(), Vec::new(), vec![ValueId(0)])
        };
        Func {
            name: "f".to_owned(),
            params: vec![Param {
                name: "c".to_owned(),
                ty: HirType::Bool,
                origin: origin.clone(),
                shape: ParamShape::Ordinary,
                known: Facts::TOP,
                written: None,
            }],
            return_type: HirType::Void,
            written_return: None,
            validation: None,
            written_return_elements: Vec::new(),
            result_absent: Absent::Impossible,
            values,
            blocks: vec![
                Block {
                    params: Vec::new(),
                    ops: entry_ops,
                    terminator: Terminator::Branch {
                        cond: ValueId(0),
                        then_target: BlockId(1),
                        then_args: from_entry,
                        else_target: BlockId(2),
                        else_args: Vec::new(),
                    },
                },
                Block {
                    params: exit_params,
                    ops: Vec::new(),
                    terminator: Terminator::Unreachable,
                },
                Block {
                    params: Vec::new(),
                    ops: vec![ValueId(1), ValueId(2)],
                    terminator: Terminator::Branch {
                        cond: ValueId(0),
                        then_target: BlockId(1),
                        then_args: from_handle,
                        else_target: BlockId(3),
                        else_args: Vec::new(),
                    },
                },
                Block {
                    params: Vec::new(),
                    ops: Vec::new(),
                    terminator: Terminator::Return(None),
                },
            ],
            origin: origin.clone(),
            exported: false,
            raises: false,
            initializes_receiver: false,
            abstract_declaration: false,
            async_result: None,
            frame: None,
            obligations: Vec::new(),
            exact: ExactArithmetic::default(),
        }
    }

    /// A handle made after a shared exit it does not dominate is still held
    /// to the end when that exit is entered without it: through the blocks
    /// it dominates, given back on the edge into the exit (#1711). The
    /// region's own rule, which every exit must be dominated for, still says
    /// no.
    #[test]
    fn a_handle_is_held_past_a_shared_exit_entered_without_it() {
        use crate::hir::ValueId;
        let func = after_a_shared_exit(false);
        let live = super::liveness::analyze(&func).expect("complete liveness");
        let mut regions = super::CallRegions::of(&func);
        let through = regions
            .handle_held_through(ValueId(1), &live)
            .expect("held past the shared exit");
        let mut blocks: Vec<usize> = through.into_iter().collect();
        blocks.sort_unstable();
        assert_eq!(blocks, vec![2, 3]);
        assert!(regions.value_held_through(ValueId(1)).is_none());
        assert_eq!(
            super::held_to_the_end(&func, &mut regions, &live)
                .into_iter()
                .map(|(handle, _)| handle)
                .collect::<Vec<_>>(),
            vec![ValueId(1), ValueId(2)]
        );
    }

    /// The control: the same exit receiving a view of the handle through a
    /// block parameter reads the handle, so nothing holds it past that exit.
    #[test]
    fn a_shared_exit_that_receives_a_view_of_the_handle_refuses_the_hold() {
        use crate::hir::ValueId;
        let func = after_a_shared_exit(true);
        let live = super::liveness::analyze(&func).expect("complete liveness");
        let mut regions = super::CallRegions::of(&func);
        assert!(regions.handle_held_through(ValueId(1), &live).is_none());
        assert!(regions.handle_held_through(ValueId(2), &live).is_none());
    }
}
