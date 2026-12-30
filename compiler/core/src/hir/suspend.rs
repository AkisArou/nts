//! Making an `async` function resumable.
//!
//! # What this is
//!
//! An `async` function that contains an `await` cannot be a C function. It has
//! to be able to stop in the middle, hand control back to the event loop, and
//! *resume* later — in a different call, with its locals intact. It becomes a
//! state machine plus a managed frame, rather than a stackful fiber.
//!
//! ```text
//! async function f(n) { return await g(n); }
//!
//!         becomes
//!
//! f(n)              frame = new Frame; frame.n = n;
//!                   frame.result = promise_new();
//!                   f__resume(frame);
//!                   return frame.result;
//!
//! f__resume(frame)  switch (frame.state) { 0: goto b0; 1: goto r1; }
//!                b0: p = g(frame.n);
//!                    frame.awaited = p; frame.state = 1;
//!                    promise_subscribe(p, f__resume, frame);
//!                    return;                       <- the suspension
//!                r1: v = promise_number(frame.awaited);
//!                    promise_fulfill_number(frame.result, v);
//!                    return;
//! ```
//!
//! # Why the frame is an ordinary object
//!
//! It is a synthetic class, exactly as a closure is. That is not a shortcut: a
//! frame *is* captured state, which is what an object is — so it inherits the
//! layout, the descriptor, the precise tracing, the escape analysis and the
//! reference counting rather than needing a second mechanism for each. That is
//! the argument for frames over fibers: nothing is hidden on a native stack
//! that a collector would have to learn to scan.
//!
//! # Why it is a pass rather than part of lowering
//!
//! Which values must live in the frame is a whole-function question — the ones
//! that are live *across* a suspension — and the AST walk that lowers a body is
//! in no position to answer it. Here the function is already SSA with a control
//! flow graph, and [`super::liveness`] answers it directly.
//!
//! # Spilling
//!
//! A value live across a suspension and neither a parameter nor the function's
//! own result needs a frame slot, and every use of it rewritten to a load.
//! [`crossing`] finds them, [`frame_fields`] gives them slots, and [`reload`]
//! and [`carry`] rewrite the uses. The alternative — dropping the value and
//! resuming with whatever the register held — is the kind of wrong that runs.
//!
//! This paragraph said the work was *not done* for some time after it was, and
//! record 0101 is about what that costs: a comment claiming a gap gets
//! believed, and the belief is what does the damage.
//!
//! # Generators
//!
//! `function*` is the same machine. See [`Mode`]: what differs is who resumes
//! it, and everything else follows from that one sentence.

use nts_diagnostics::Diagnostic;

use super::{
    Callee, Field, Func, HirType, Layout, ManagedType, Op, OpKind, Program, Terminator, TypeId,
    ValueId,
};

/// Fixed frame fields, before the parameters.
///
/// `state` is where the resumption continues: `0` is the start, `k` the
/// suspension numbered `k`, and `-1` finished. A **generator closed while
/// suspended** at `k` has `-(k + 1)` written here before it is resumed
/// (`IteratorClose`, `return()`), clear of `-1`: the dispatch sends it to the
/// same landing, where a `yield` whose value is read answers `true` --
/// resumed to return -- and the body leaves through its `finally`s. A `yield`
/// with nothing to run on the way out reads no value, and its state falls to
/// the finished block.
pub const FIELD_STATE: u32 = 0;
/// A synchronous `throw()` resumes state `k` as `THROW_STATE + k` with its
/// reason in the raise slot. Only yields with a handler or cleanup recognize
/// this range. The default exit leaves the reason for the requester to take.
pub(super) const THROW_STATE: i32 = 1 << 30;
/// A frame reachable from `throw()` holds this state while authored code runs.
pub(super) const EXECUTING_STATE: i32 = i32::MIN;
pub(super) const STATE_TYPE: HirType = HirType::Int {
    bits: 32,
    signed: true,
};
const FIELD_RESULT: u32 = 1;
const FIELD_AWAITED: u32 = 2;
const FIXED_FIELDS: u32 = 3;

/// Where an **async** generator keeps the promise for the step in progress.
///
/// Public because the two halves are in different files and must not each pick
/// a number: [`rewrite`] settles this field and the `for await` that drives the
/// generator is what fills it, one step at a time. A slot numbered twice is a
/// slot two places have to agree about, and they would agree until one moved.
///
/// After `state`, `yielded` and `awaited`, which is forced rather than chosen:
/// the first two are the prefix every frame shares with the abstract generator,
/// so a walk reading `yielded` by number reads it correctly off a synchronous
/// frame and an asynchronous one alike.
pub const FIELD_STEP_RESULT: u32 = 3;

/// The element a generator most recently yielded.
///
/// Slot one, where an `async` frame keeps its promise, because a generator has
/// neither a promise nor anything awaited: it has two fixed fields where an
/// `async` frame has three. The walk reads this by number, which is why it is
/// public -- the layout is built here and named there.
pub const FIELD_YIELDED: u32 = 1;

/// Which protocol a function's suspensions speak.
///
/// The state machine is the same in both: cut the body at each suspension,
/// spill what is live across one, dispatch on a stored state. What differs is
/// *who resumes it and with what*. An `await` hands control to the event loop
/// and comes back through a subscription; a `yield` hands control to whoever is
/// walking the generator and comes back when they ask for another element.
///
/// So an `async` frame carries a promise to settle and the thing most recently
/// awaited, and its resumption returns nothing -- there is no caller left to
/// return to. A generator's carries the element it stopped on, and its
/// resumption returns *done*, to the caller that is still standing there.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// `awaits`: whether any `await` in it waits on a promise. One whose every
    /// `await` takes a value in hand ([`super::settled`]) has nothing to keep
    /// in an `awaited` slot, so its frame has none.
    Async {
        awaits: bool,
    },
    Generator,
    /// `async function*`: both protocols, in one frame.
    ///
    /// It suspends on an `await` the way [`Self::Async`] does -- leaving a
    /// subscription and returning to nobody -- and on a `yield` it settles the
    /// promise **the consumer made for this step**. So it has a `result` like an
    /// `async` frame and a `yielded` like a generator's, and its resumption
    /// returns nothing: by the time a step finishes there may be no caller left
    /// standing in front of it.
    ///
    /// `done` rides that promise as a number, `0` or `1`, rather than on a
    /// helper of its own. `nts_promise_fulfill_number` and `nts_promise_number`
    /// already exist and are already named by all three backends, and a new
    /// runtime helper reds every backend that has not learned it yet -- with
    /// `bench-agree` having no allowance list, that is a landing blocked on
    /// another lane rather than a line of C.
    ///
    /// `queued`: whether its class answers requests made by hand
    /// ([`super::GeneratorFrame::queued`]), whose frame begins with
    /// [`queued_generator_prefix`] and whose promises carry an
    /// `IteratorResult`. Either way the *body* settles, where it stops and
    /// where it ends (`lower::async_generators`); what is left here is the
    /// state machine.
    AsyncGenerator {
        queued: bool,
    },
}

impl Mode {
    /// How many fields sit before the parameters.
    fn fixed(self) -> u32 {
        match self {
            Self::Async { awaits: true } => FIXED_FIELDS,
            // `state` and `result`: no promise is ever awaited.
            Self::Async { awaits: false } => FIXED_FIELDS - 1,
            // `state` and `yielded`, and nothing else.
            Self::Generator => 2,
            // `state`, `yielded`, `awaited`, `result`.
            Self::AsyncGenerator { queued: false } => 4,
            // `state`, `sent`, `awaited`, `result`, `kind`, `head`, `tail`.
            Self::AsyncGenerator { queued: true } => 7,
        }
    }

    /// Where the promise being settled lives, for the modes that settle one.
    ///
    /// **Not a constant, because the two disagree about slot 1.** An `async`
    /// frame keeps its promise there and a generator keeps its element, and an
    /// async generator needs the element at 1 -- that is the prefix every frame
    /// shares with the abstract generator, and a walk that reads `yielded` by
    /// number reads it off whichever frame arrives. So the promise goes after
    /// the two it cannot displace.
    fn result(self) -> Option<u32> {
        match self {
            Self::Async { .. } => Some(FIELD_RESULT),
            Self::Generator => None,
            Self::AsyncGenerator { .. } => Some(FIELD_STEP_RESULT),
        }
    }

    /// Where the thing most recently awaited lives.
    fn awaited(self) -> Option<u32> {
        match self {
            Self::Async { awaits: true } | Self::AsyncGenerator { .. } => Some(FIELD_AWAITED),
            Self::Async { awaits: false } | Self::Generator => None,
        }
    }

    /// Whether this mode's resumption answers its caller or settles a promise.
    fn settles(self) -> bool {
        matches!(self, Self::Async { .. } | Self::AsyncGenerator { .. })
    }
}

/// The synthetic type id for the `n`th frame.
///
/// In the frames' own part of the synthetic space -- see `SYNTHETIC_FRAMES`.
///
/// It used to start where the closures' part now begins, which was safe only
/// because neither ever ran to 2^19 entries, and left no way to tell a frame's
/// id from a closure's.
fn frame_type(index: usize) -> TypeId {
    let id = super::SYNTHETIC_FRAMES + u32::try_from(index).unwrap_or(0);
    debug_assert!(
        id < super::SYNTHETIC_CLOSURES,
        "more suspended frames than the synthetic id space holds"
    );
    TypeId(id)
}

fn frame_names(function: &str) -> (String, String) {
    (format!("{function}#frame"), resume_name(function))
}

fn generator_constructor(func: &Func) -> &str {
    func.frame
        .as_ref()
        .and_then(|frame| frame.parameter_entry.as_deref())
        .unwrap_or(&func.name)
}

/// What a function's resumption is called.
///
/// Public because a `for...of` over a generator calls it, and is lowered long
/// before this pass builds it. One function so that the two spellings cannot
/// drift apart into a link error.
#[must_use]
pub fn resume_name(function: &str) -> String {
    format!("{function}{RESUME_SUFFIX}")
}

/// The function [`resume_name`] was given, read back from the name it made.
///
/// Only a spelling: a source function may be called `x__resume` too, so a
/// reader that needs the generator confirms where the stepped frame came from
/// (`refused::missing_callee`).
#[must_use]
pub fn resumed_function(name: &str) -> Option<&str> {
    name.strip_suffix(RESUME_SUFFIX)
        .filter(|function| !function.is_empty())
}

const RESUME_SUFFIX: &str = "__resume";

/// Every value that is still needed on the far side of a suspension.
///
/// These are the ones that cannot be C locals: the function returns at each
/// `await`, so the C frame holding them is gone by the time the resumption
/// runs. They go in the managed frame, and every use of one becomes a load.
///
/// Computed on the *original* function rather than on the split one, which is
/// what avoids building the body twice. At an `await` in block `b` at position
/// `p`, what is live is whatever leaves `b` plus whatever the rest of `b`
/// reads, minus whatever `b` defines at or after `p` -- that last part being
/// the values that do not exist yet when the suspension happens.
fn crossing(func: &Func) -> Result<rustc_hash::FxHashSet<ValueId>, super::liveness::Failure> {
    let live = super::liveness::analyze(func)?;
    let mut crossing = rustc_hash::FxHashSet::default();
    for (index, block) in func.blocks.iter().enumerate() {
        for (at, value) in block.ops.iter().enumerate() {
            if !matches!(
                func.values[value.0 as usize].kind,
                OpKind::Await { .. } | OpKind::Yield { .. }
            ) {
                continue;
            }
            let later: rustc_hash::FxHashSet<ValueId> = block.ops[at..].iter().copied().collect();
            let mut consider = |operand: ValueId| {
                // The frame is the resumption's own parameter on every side.
                if !later.contains(&operand) && !is_own_frame(func, operand) {
                    crossing.insert(operand);
                }
            };
            for operand in live.live_out(super::BlockId(u32::try_from(index).unwrap_or(0))) {
                consider(*operand);
            }
            for op in &block.ops[at + 1..] {
                for operand in super::operands_of(&func.values[op.0 as usize].kind) {
                    consider(operand);
                }
            }
            for operand in super::operands_of_terminator(&block.terminator) {
                consider(operand);
            }
            // What a rejection owes its handler crosses the suspension too, and
            // it is the one set that does not follow from liveness: the values
            // are read *at* the `await` as far as the analysis is concerned, so
            // one used nowhere else dies there -- and the landing block, which
            // is where the jump into the handler is built, is reached from the
            // dispatch and dominated by nothing that defined it.
            //
            // `NotDominated { value: %14, used_in: b6 }`, from the first
            // program whose `try` had both a `throw` and an `await` and a local
            // they disagreed about.
            if let OpKind::Await {
                rejects_to: Some(rejection),
                ..
            } = &func.values[value.0 as usize].kind
            {
                for (slot, arg) in rejection.args.iter().enumerate() {
                    // Not the reason: its slot holds the handler's own
                    // parameter as a placeholder, and the value that arrives
                    // there is read from the promise at the landing.
                    if slot != rejection.reason_at {
                        consider(*arg);
                    }
                }
                // **And whatever the handler's body reads, which its arguments
                // are not.** The loop above covers what is *passed* to the
                // handler; a handler is a block like any other and can read any
                // value that was live before the `await`, without it appearing
                // in `args`.
                //
                // `NotDominated { value: %4, used_in: b8 }` in
                // `Closure48#call__resume`: a closure read from the captured
                // environment before the suspension and *called* by the
                // rejection path. It is not an argument, it is not read between
                // the `await` and the end of its block, and the handler is
                // reached from the dispatch -- so all three of the sets above
                // miss it, each for its own reason.
                //
                // `live_in` of the handler is exactly the set, and it is
                // available because `crossing` runs on the **unsplit**
                // function, where the handler is an ordinary block that
                // liveness has already solved. The paragraph above discovered
                // this failure once and fixed the half of it that its own
                // program exercised.
                for operand in live.live_in(rejection.handler) {
                    consider(*operand);
                }
            }
        }
    }
    Ok(crossing)
}

/// Whether a value is the frame the function itself runs in
/// ([`OpKind::OwnFrame`]), which the resumption is handed.
fn is_own_frame(func: &Func, value: ValueId) -> bool {
    matches!(func.values[value.0 as usize].kind, OpKind::OwnFrame)
}

/// Whether a function needs a frame, including generators with no yields.
fn suspends(func: &Func) -> bool {
    func.frame.is_some()
        || func
            .values
            .iter()
            .any(|op| matches!(op.kind, OpKind::Await { .. } | OpKind::Yield { .. }))
}

/// The second name a function about to be split provides.
///
/// [`super::drop_callers_of_refused`] runs *before* this pass and drops any
/// function calling a name that is not in `funcs`. A `for...of` over a
/// generator calls the resumption, which does not exist yet, so without this
/// every such loop is dropped as calling something refused. A function that is
/// going to be split into two provides both of its names.
#[must_use]
pub fn provides(func: &Func) -> Option<String> {
    suspends(func).then(|| frame_names(generator_constructor(func)).1)
}

/// Rewrite every `async` function that awaits into a state machine.
///
/// Returns a diagnostic per function it could not transform. Those functions are
/// left containing `Await`, which nothing downstream accepts — the caller drops
/// them, the way it drops any refused function.
pub fn transform(program: &mut Program) -> Vec<Diagnostic> {
    transform_with_sites(program, |_, _, _, _| {})
}

pub(super) fn transform_with_sites(
    program: &mut Program,
    mut move_sites: impl FnMut(&str, &str, fn(ValueId) -> ValueId, bool),
) -> Vec<Diagnostic> {
    share_generator_body(program, &mut move_sites);
    let mut refusals = Vec::new();
    let mut added: Vec<Func> = Vec::new();
    let mut layouts: Vec<Layout> = Vec::new();
    // The frames only a raising body has claimed so far.
    let mut raising_frames: rustc_hash::FxHashSet<TypeId> = rustc_hash::FxHashSet::default();
    let mut dropped: Vec<usize> = Vec::new();
    // Read before any function is rewritten: a variant is a copy of a body
    // that never suspends, which no rewrite below touches.
    let variants = super::settled::variants(program);
    let mut called: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();

    for index in 0..program.funcs.len() {
        if !suspends(&program.funcs[index]) {
            continue;
        }
        let settling = super::settled::settle_awaits(&program.funcs[index], &variants);
        let no_settled = rustc_hash::FxHashSet::default();
        let (func, settled) = settling
            .as_ref()
            .map_or((&program.funcs[index], &no_settled), |(func, settled)| {
                (func, settled)
            });
        let rewritten = rewrite(func, index, &program.layouts, settled);
        if rewritten.is_ok() {
            for await_op in settled {
                if let OpKind::Await { promise, .. } = &func.values[await_op.0 as usize].kind
                    && let OpKind::Call {
                        callee: super::Callee::Direct(variant),
                        ..
                    } = &func.values[promise.0 as usize].kind
                {
                    called.insert(variant.clone());
                }
            }
        }
        match rewritten {
            Ok(Rewritten {
                entry,
                resume,
                layout,
            }) => {
                move_sites(
                    &program.funcs[index].name,
                    &resume.name,
                    resume_value,
                    false,
                );
                if let Some(frame) = &program.funcs[index].frame {
                    program.generators.push(super::GeneratorResumption {
                        constructor: generator_constructor(&program.funcs[index]).to_owned(),
                        resume: resume.name.clone(),
                        frame: frame.clone(),
                    });
                }
                let raises = program.funcs[index].raises;
                program.funcs[index] = entry;
                added.push(resume);
                // **One type id, one layout.** A raising copy of a generator is a second *body*
                // over the same suspended state: `upTo` and `upTo@raises` are both lowered with
                // the same reserved frame index, so `func.frame` is `managed<generator#0>` in
                // both and this pass would build `upTo#frame` and `upTo@raises#frame` -- two
                // layouts claiming one id.
                //
                // `collect_layouts`' merge keeps whichever arrives first and discards the other
                // **silently**, which is the shape `5ce8d7388` added `Invalid::DisputedLayout`
                // for after `url` shipped `inspectDefaultOptions.colors` true from it. In C the
                // second struct is dead; the JVM lane wrote the class anyway and its `resume()`
                // passed itself to a static taking the *first* frame -- a `VerifyError`, which
                // nothing loaded, so nothing ran wrongly and only their verifier could see it.
                // 130 such layouts across the corpora.
                //
                // **Sharing is also the right answer and not just the cheap one.** The frame is
                // one object: either body may allocate it, `upTo@raises__resume(frame)` takes
                // the one the original's prologue made, and the fields come from the same
                // declaration so they are the same fields at the same offsets. Giving the copy
                // an id of its own would be the converse mistake -- making a representation
                // carry identity, which `canonicalize_objects`' own comment records a wrong
                // answer from (`new B() instanceof A` answering `true`).
                //
                // Both copies of a synchronous body use the same suspension
                // points and spills. The original's layout contributes the
                // name and ordinary selector: a step that tests for no raise
                // dispatches there, and a raising body behind it would record the
                // throw and let its caller run on. Once split,
                // fill_raising_resumptions adds any requested raising selector.
                //
                // Keyed on the id rather than on the name's suffix, because that is the
                // invariant being kept. `function_copies` puts the plain copy first and
                // the closures' copies come the other way round, so the original's
                // replaces a raising body's.
                let claimed =
                    |existing: &Layout| existing.types.iter().any(|ty| layout.types.contains(ty));
                if let Some(first) = layouts.iter().position(claimed) {
                    if !raises
                        && layouts[first]
                            .types
                            .iter()
                            .any(|ty| raising_frames.remove(ty))
                    {
                        layouts[first] = layout;
                    }
                } else if !program.layouts.iter().any(claimed) {
                    if raises {
                        raising_frames.extend(layout.types.iter().copied());
                    }
                    layouts.push(layout);
                }
            }
            Err(diagnostic) => {
                refusals.push(diagnostic);
                // Left in the program it would reach the backend still holding
                // an `Await`, which has no C. Removing it makes the caller's
                // call a call to nothing, which `drop_callers_of_refused`
                // already knows how to turn into a diagnostic of its own.
                dropped.push(index);
            }
        }
    }
    for index in dropped.into_iter().rev() {
        program.funcs.remove(index);
    }
    program.funcs.extend(added);
    // Only the variants some `await` now calls: a static function nothing
    // calls is a warning C compilers make an error of.
    program.funcs.extend(
        variants
            .into_values()
            .filter(|variant| called.contains(&variant.name)),
    );
    answer_for_frames(program, &layouts);
    program.layouts.extend(layouts);
    fill_raising_resumptions(program);
    refusals.extend(declare_resumptions(program));
    refusals
}

/// Let an `instanceof` naming an abstract generator answer for its frames.
///
/// A test made where a value's type says nothing -- an elision pattern over an
/// erased value asking whether it holds a generator -- names the abstract
/// `Generator<T, …>`, the class every frame yielding `T` extends. The lowering
/// cannot name the frames: their layouts are made here, after
/// `drop_classes_without_layouts` has kept only the ids a layout claims. So the
/// pass that makes a frame adds it to every test of the class it extends, as
/// `classes_under` lists a subclass for a declared class.
fn answer_for_frames(program: &mut Program, frames: &[Layout]) {
    let mut extending: rustc_hash::FxHashMap<TypeId, Vec<TypeId>> =
        rustc_hash::FxHashMap::default();
    for frame in frames {
        if let (Some(base), Some(&id)) = (frame.base, frame.types.first()) {
            extending.entry(base).or_default().push(id);
        }
    }
    if extending.is_empty() {
        return;
    }
    for func in &mut program.funcs {
        for op in &mut func.values {
            let OpKind::InstanceOf { classes, .. } = &mut op.kind else {
                continue;
            };
            let added: Vec<TypeId> = classes
                .iter()
                .filter_map(|class| extending.get(class))
                .flatten()
                .copied()
                .collect();
            if added.is_empty() {
                continue;
            }
            classes.extend(added);
            classes.sort_unstable_by_key(|class| class.0);
            classes.dedup();
        }
    }
}

/// Lowering names the raising entry before suspended layouts or the final
/// set of dispatch selectors exist. Resolve it only if a surviving call uses it.
pub(super) const RAISING_RESUME_PLACEHOLDER: u32 = u32::MAX;

fn requested_resumptions(program: &Program) -> rustc_hash::FxHashSet<&str> {
    program
        .funcs
        .iter()
        .flat_map(|func| {
            func.blocks
                .iter()
                .flat_map(|block| &block.ops)
                .map(|id| &func.values[id.0 as usize])
        })
        .filter_map(|op| match &op.kind {
            OpKind::Call {
                callee:
                    super::Callee::Virtual {
                        slot: RAISING_RESUME_PLACEHOLDER,
                        declared,
                    },
                ..
            } => Some(declared.as_str()),
            _ => None,
        })
        .collect()
}

/// A frame can be resumed first by an ordinary call and then by a call with
/// a handler. Number its suspensions and assign its spills from one body.
/// The two entries differ in what happens at an escaping throw.
fn share_generator_body(
    program: &mut Program,
    copy_sites: &mut impl FnMut(&str, &str, fn(ValueId) -> ValueId, bool),
) {
    let pairs = generator_body_pairs(program);
    for (ordinary, raising) in pairs {
        let mut body = program.funcs[raising].clone();
        let original = &mut program.funcs[ordinary];
        copy_sites(&body.name, &original.name, |value| value, true);
        body.name.clone_from(&original.name);
        body.frame.clone_from(&original.frame);
        body.exported = original.exported;
        body.raises = false;
        *original = body;
    }
}

fn generator_body_pairs(program: &Program) -> Vec<(usize, usize)> {
    let raising_bodies: Vec<_> = program
        .funcs
        .iter()
        .enumerate()
        .filter(|(_, body)| body.raises && synchronous_generator(body))
        .collect();
    if raising_bodies.is_empty() {
        return Vec::new();
    }
    let requested = requested_resumptions(program);
    let direct = directly_requested_raising_resumptions(program);
    let families: rustc_hash::FxHashSet<_> = program
        .layouts
        .iter()
        .filter(|layout| {
            program
                .member_origins
                .generator_resume
                .and_then(|slot| layout.methods.get(&slot))
                .is_some_and(|ordinary| {
                    requested
                        .contains(format!("{ordinary}{}", super::lower::RAISING_SUFFIX).as_str())
                })
        })
        .flat_map(|layout| layout.types.iter().copied())
        .collect();
    let ordinary: rustc_hash::FxHashMap<_, _> = program
        .funcs
        .iter()
        .enumerate()
        .filter(|(_, body)| synchronous_generator(body) && !body.raises)
        .map(|(index, body)| (body.name.as_str(), index))
        .collect();
    raising_bodies
        .into_iter()
        .filter_map(|(raising, body)| {
            let frame = body.frame.as_ref()?;
            if !families.contains(&frame.declared)
                && !direct.contains(resume_name(generator_constructor(body)).as_str())
            {
                return None;
            }
            let name = body.name.strip_suffix(super::lower::RAISING_SUFFIX)?;
            let ordinary = *ordinary.get(name)?;
            Some((ordinary, raising))
        })
        .collect()
}

fn synchronous_generator(body: &Func) -> bool {
    body.frame
        .as_ref()
        .is_some_and(|frame| frame.kind == super::GeneratorKind::Sync)
}

fn directly_requested_raising_resumptions(program: &Program) -> rustc_hash::FxHashSet<&str> {
    program
        .funcs
        .iter()
        .flat_map(|func| {
            func.blocks
                .iter()
                .flat_map(|block| &block.ops)
                .map(|id| &func.values[id.0 as usize])
        })
        .filter_map(|op| match &op.kind {
            OpKind::Call {
                callee: Callee::Direct(name),
                ..
            } if resumed_function(name)
                .is_some_and(|name| name.ends_with(super::lower::RAISING_SUFFIX)) =>
            {
                Some(name.as_str())
            }
            _ => None,
        })
        .collect()
}

fn fill_raising_resumptions(program: &mut Program) {
    let Some(ordinary_slot) = program.member_origins.generator_resume else {
        return;
    };
    let requested: rustc_hash::FxHashSet<_> = requested_resumptions(program)
        .into_iter()
        .map(str::to_owned)
        .collect();
    if requested.is_empty() {
        return;
    }
    let slot = program
        .layouts
        .iter()
        .flat_map(|layout| layout.methods.keys().copied())
        .chain(program.member_origins.dispatch.keys().copied())
        .max()
        .map_or(0, |last| last + 1);
    let mut families = rustc_hash::FxHashSet::default();
    for layout in &mut program.layouts {
        let Some(ordinary) = layout.methods.get(&ordinary_slot) else {
            continue;
        };
        let raising = format!("{ordinary}{}", super::lower::RAISING_SUFFIX);
        if requested.contains(&raising) {
            layout.methods.insert(slot, raising);
            families.extend(layout.types.iter().copied());
        }
    }
    let raising_bodies: rustc_hash::FxHashMap<_, _> = program
        .generators
        .iter()
        .filter_map(|body| {
            let name = body
                .constructor
                .strip_suffix(super::lower::RAISING_SUFFIX)?;
            Some((resume_name(name), body.resume.clone()))
        })
        .collect();
    for layout in &mut program.layouts {
        if layout.base.is_some_and(|base| families.contains(&base))
            && let Some(ordinary) = layout.methods.get(&ordinary_slot)
        {
            let raising = raising_bodies.get(ordinary).unwrap_or(ordinary).clone();
            layout.methods.insert(slot, raising);
        }
    }
    for op in program.funcs.iter_mut().flat_map(|func| &mut func.values) {
        if let OpKind::Call {
            callee: super::Callee::Virtual { slot: at, .. },
            ..
        } = &mut op.kind
            && *at == RAISING_RESUME_PLACEHOLDER
        {
            *at = slot;
        }
    }
}

/// Give every abstract generator a resumption to dispatch through.
///
/// A walk over a generator that arrived from elsewhere is a virtual call, and
/// the callee it names is `Generator0#resume` — which nothing defines, because
/// an abstract generator has no body. Without this the call reaches a name the
/// program does not declare, and the C backend answers "NTS2006 no declaration
/// for `Generator0#resume` to take a signature from" -- declining the *caller*
/// for a reason that names the callee.
///
/// This is [`super::Func::abstract_declaration`], and it is the same shape as
/// `declare_interface_methods` one pass earlier — including where the signature
/// comes from. **An implementer's, not a synthesized one.** Every resumption
/// must agree with the others about the descriptor or dispatching through the
/// slot is meaningless, and taking the signature from one of them makes that
/// agreement checkable: a backend comparing an override against what it
/// overrides sees a real disagreement, where a signature invented here would be
/// a third opinion none of them held.
///
/// Here, after the resumptions exist. There is nothing to copy from before.
///
/// **An abstract generator no frame extends has no resumption to copy**, and
/// nothing to dispatch to: it is uninhabited. A `function*` declaration stored
/// as `() => Generator<number>` keeps its own `Generator<number, void, any>`
/// -- it is written before it is stored, so no context gives it another
/// (`generator_in_context` in lowering) -- and a value stepped through the
/// signature is typed as the one no frame extends. Every backend declined the
/// stepping function for a callee it could not find; it is refused here by
/// name instead ([`refuse_uninhabited`]).
fn declare_resumptions(program: &mut Program) -> Vec<Diagnostic> {
    let mut declare: Vec<Func> = Vec::new();
    let mut uninhabited: Vec<(String, super::GeneratorKind)> = Vec::new();
    for at in 0..program.layouts.len() {
        let layout = &program.layouts[at];
        // An abstract generator is a layout lowering recorded as one, with the
        // protocol it speaks (`Program::abstract_generators`). The frames that
        // extend it are not one.
        let Some(&declared) = layout.types.first() else {
            continue;
        };
        let Some(kind) = layout
            .types
            .iter()
            .find_map(|ty| program.abstract_generators.get(ty).copied())
        else {
            continue;
        };
        for (&slot, name) in &layout.methods {
            if program.funcs.iter().any(|func| func.name == *name) {
                continue;
            }
            let Some(body) = program
                .layouts
                .iter()
                .filter(|frame| frame.base == Some(declared))
                .find_map(|frame| {
                    let overrode = frame.methods.get(&slot)?;
                    program.funcs.iter().find(|func| func.name == *overrode)
                })
            else {
                uninhabited.push((name.clone(), kind));
                continue;
            };
            declare.push(resumption_declaration(body, name, declared));
        }
    }
    program.funcs.extend(declare);
    refuse_uninhabited(program, &uninhabited)
}

fn resumption_declaration(body: &Func, name: &str, declared: super::TypeId) -> Func {
    let mut shell = body.clone();
    name.clone_into(&mut shell.name);
    if let Some(receiver) = shell.params.first_mut() {
        receiver.ty = HirType::Managed(ManagedType::Object(declared));
    }
    shell.values.truncate(shell.params.len());
    shell.blocks = vec![super::Block {
        params: Vec::new(),
        ops: Vec::new(),
        terminator: Terminator::Unreachable,
    }];
    shell.exported = false;
    shell.initializes_receiver = false;
    shell.async_result = None;
    shell.frame = None;
    shell.abstract_declaration = true;
    shell
}

/// Refuse every function that steps a generator through an abstract generator
/// no frame extends, `(resumption, the protocol it speaks)`.
///
/// Each one dispatches to a resumption nothing defines or declares, and the
/// sentence is about the generator rather than the callee: C and LLVM said "no
/// declaration for `Generator0#resume`", the JVM "a virtual call to
/// `Generator0#resume`, which is not in this program", and Wasm "callable
/// `Generator0` declares no entry". Recorded in [`Program::uncompiled`] as well
/// as reported, and removed, so its callers are refused after it by
/// `drop_callers_of_refused`.
fn refuse_uninhabited(
    program: &mut Program,
    uninhabited: &[(String, super::GeneratorKind)],
) -> Vec<Diagnostic> {
    if uninhabited.is_empty() {
        return Vec::new();
    }
    let mut refusals = Vec::new();
    let mut refused: Vec<(String, String)> = Vec::new();
    for func in &program.funcs {
        let step = func
            .blocks
            .iter()
            .flat_map(|block| &block.ops)
            .find_map(|&op| {
                let value = func.value(op);
                let OpKind::Call {
                    callee: Callee::Virtual { declared, .. },
                    ..
                } = &value.kind
                else {
                    return None;
                };
                let (_, kind) = uninhabited.iter().find(|(name, _)| name == declared)?;
                Some((value, *kind))
            });
        let Some((value, kind)) = step else {
            continue;
        };
        let (spelled, declaration) = match kind {
            super::GeneratorKind::Sync => ("Generator<…>", "a `function*`"),
            super::GeneratorKind::Async => ("AsyncGenerator<…>", "an `async function*`"),
        };
        let why = format!(
            "a generator stepped as `{spelled}`, which no generator in this program extends -- \
             {declaration} declaration stored as a function type whose `{spelled}` is not its own \
             keeps its own"
        );
        refusals.push(Diagnostic::error(
            "NTS1001",
            why.clone(),
            value.origin.location,
        ));
        refused.push((func.name.clone(), why));
    }
    program
        .funcs
        .retain(|func| !refused.iter().any(|(name, _)| *name == func.name));
    program.uncompiled.extend(
        refused
            .into_iter()
            .map(|(name, reason)| crate::hir::Uncompiled::refused(name, reason)),
    );
    refusals
}

struct Rewritten {
    entry: Func,
    resume: Func,
    layout: Layout,
}

fn refuse(func: &Func, what: &str) -> Diagnostic {
    Diagnostic::error(
        "NTS1001",
        format!("{what} is not supported by this lowering yet"),
        func.origin.location,
    )
}

/// Where each suspension is, in the order the state numbers run.
///
/// State 0 is the function's start, so the first `await` resumes into state 1.
fn suspensions(func: &Func) -> Vec<(usize, usize, ValueId)> {
    let mut found = Vec::new();
    for (block, body) in func.blocks.iter().enumerate() {
        for (at, value) in body.ops.iter().enumerate() {
            if matches!(
                func.values[value.0 as usize].kind,
                OpKind::Await { .. } | OpKind::Yield { .. }
            ) {
                found.push((block, at, *value));
            }
        }
    }
    found
}

/// The awaits of a value in hand, and where one of them may find a promise
/// still in the `awaited` slot.
struct InHand<'a> {
    /// The awaits whose operand is a value rather than a promise
    /// ([`super::settled`]).
    settled: &'a rustc_hash::FxHashSet<ValueId>,
    /// Those of them an await of a promise can reach: there the slot may hold
    /// the promise it left, which nothing reads again.
    held: rustc_hash::FxHashSet<ValueId>,
}

/// The settled awaits an await of a promise reaches, along any path through
/// `func`'s blocks, its rejection edges included.
///
/// Conservative in the safe direction: a settled await in between, which
/// empties the slot, is not taken as emptying it for what follows. Where no
/// promise await comes first -- a loop of settled awaits before the frame's
/// one `await` of a promise -- the slot is still as the allocator left it, and
/// clearing it would be a load, a test and a store for nothing at every one.
fn held_at(
    func: &Func,
    settled: &rustc_hash::FxHashSet<ValueId>,
) -> rustc_hash::FxHashSet<ValueId> {
    let is_promise_await = |value: &ValueId| {
        matches!(func.values[value.0 as usize].kind, OpKind::Await { .. })
            && !settled.contains(value)
    };
    let successors = |block: usize| {
        let body = &func.blocks[block];
        let mut next: Vec<usize> = body
            .terminator
            .successors()
            .into_iter()
            .map(|target| target.0 as usize)
            .collect();
        for value in &body.ops {
            if let OpKind::Await {
                rejects_to: Some(rejection),
                ..
            } = &func.values[value.0 as usize].kind
            {
                next.push(rejection.handler.0 as usize);
            }
        }
        next
    };
    let mut held = rustc_hash::FxHashSet::default();
    // Blocks entered with a promise possibly in the slot.
    let mut entered = vec![false; func.blocks.len()];
    let mut work: Vec<usize> = Vec::new();
    for (block, body) in func.blocks.iter().enumerate() {
        if let Some(first) = body.ops.iter().position(is_promise_await) {
            for value in &body.ops[first + 1..] {
                if settled.contains(value) {
                    held.insert(*value);
                }
            }
            work.extend(successors(block));
        }
    }
    while let Some(block) = work.pop() {
        if block >= entered.len() || entered[block] {
            continue;
        }
        entered[block] = true;
        for value in &func.blocks[block].ops {
            if settled.contains(value) {
                held.insert(*value);
            }
        }
        work.extend(successors(block));
    }
    held
}

/// The fields a generator's frame begins with, and none for an `async`
/// function's.
///
/// A queued one begins with exactly the class it extends, whose fields name the
/// class's own `IteratorResult` and request; the others are built from the
/// element alone.
fn frame_prefix(func: &Func, layouts: &[Layout], mode: Mode) -> Result<Vec<Field>, Diagnostic> {
    let Some(frame) = func.frame.as_ref() else {
        return Ok(Vec::new());
    };
    match mode {
        Mode::AsyncGenerator { queued: true } => layouts
            .iter()
            .find(|layout| layout.types.contains(&frame.declared))
            .map(|layout| layout.fields.clone())
            .filter(|fields| u32::try_from(fields.len()).ok() == Some(mode.fixed()))
            .ok_or_else(|| refuse(func, "an async generator whose class was not laid out")),
        Mode::AsyncGenerator { queued: false } => Ok(async_generator_prefix(&frame.yields)),
        Mode::Generator | Mode::Async { .. } => Ok(generator_prefix(&frame.yields)),
    }
}

fn rewrite(
    func: &Func,
    index: usize,
    layouts: &[Layout],
    settled: &rustc_hash::FxHashSet<ValueId>,
) -> Result<Rewritten, Diagnostic> {
    let points = suspensions(func);
    if points.is_empty() && func.frame.is_none() {
        return Err(refuse(func, "an `await`"));
    }
    let yields = |kind: &OpKind| matches!(kind, OpKind::Yield { .. });
    let generator = func.frame.as_ref();
    // A body that yields and a frame that says it is a generator have to agree.
    // They can disagree in one direction only -- a `yield` reached here from a
    // function the lowering did not reserve a frame for -- and that is a bug
    // rather than a program, so it is refused rather than guessed at.
    if generator.is_none() && func.values.iter().any(|op| yields(&op.kind)) {
        return Err(refuse(func, "a `yield` outside a generator"));
    }
    // **Which protocol, from the declaration rather than from the ops.** An
    // `async function*` whose body never awaits has exactly the ops of a
    // synchronous generator, so deriving the mode from what is in the function
    // would compile it as one -- and its consumer awaits a promise that the
    // resumption would never have settled. `GeneratorKind` is carried on the
    // frame for this: the lowering read the modifiers, and nothing downstream
    // has to re-derive a fact the source stated.
    let mode = match generator.map(|frame| frame.kind) {
        Some(super::GeneratorKind::Sync) => Mode::Generator,
        Some(super::GeneratorKind::Async) => Mode::AsyncGenerator {
            queued: generator.is_some_and(|frame| frame.queued),
        },
        None => Mode::Async {
            awaits: points.iter().any(|(_, _, value)| {
                matches!(func.values[value.0 as usize].kind, OpKind::Await { .. })
                    && !settled.contains(value)
            }),
        },
    };
    let result = match mode {
        Mode::Async { .. } => Some(
            func.async_result
                .ok_or_else(|| refuse(func, "an `await` outside an `async` function"))?,
        ),
        // An async generator settles one promise per *step*, and the consumer
        // makes it. There is no value in this function to map to a slot: the
        // field is written from outside and read here.
        Mode::Generator | Mode::AsyncGenerator { .. } => None,
    };

    // What goes in the frame. Order is fixed rather than incidental: the fixed
    // three, then the parameters in declaration order, then everything that has
    // to survive a suspension -- sorted, so two compilations of one program
    // produce the same layout.
    let mut slot_of: rustc_hash::FxHashMap<ValueId, u32> = rustc_hash::FxHashMap::default();
    if let Some(result) = result {
        slot_of.insert(result, FIELD_RESULT);
    }
    let fixed = mode.fixed();
    let mut next = fixed;
    for (value, op) in func.values.iter().enumerate() {
        if let OpKind::Param(slot) = op.kind {
            slot_of.insert(ValueId(u32::try_from(value).unwrap_or(0)), fixed + slot);
            next = next.max(fixed + slot + 1);
        }
    }
    let mut crossing = crossing(func).map_err(|failure| failure.diagnostic(func))?;
    // **A settled await's value crosses its own suspension.** It is read at
    // the `await` as far as liveness is concerned, where a promise would be
    // read again by the resumption out of `awaited`; a value in hand has no
    // such field, so it takes a frame slot of its own. A `void` one has
    // nothing to keep.
    for await_op in settled {
        if let OpKind::Await { promise, .. } = &func.values[await_op.0 as usize].kind
            && func.values[promise.0 as usize].ty != HirType::Void
        {
            crossing.insert(*promise);
        }
    }
    let mut spilled: Vec<ValueId> = crossing
        .into_iter()
        .filter(|value| !slot_of.contains_key(value))
        .collect();
    spilled.sort_unstable_by_key(|value| value.0);
    for value in &spilled {
        slot_of.insert(*value, next);
        next += 1;
    }

    // A generator's frame type was reserved by the lowering, because the
    // `for...of` that walks one had to name it before this pass ran; an
    // `async` frame is named here from the function's index, which nothing
    // outside this pass ever says.
    let frame_id = generator.map_or_else(|| frame_type(index), |frame| frame.ty);
    let frame_ty = HirType::Managed(ManagedType::Object(frame_id));
    let (frame_name, resume_name) = frame_names(generator_constructor(func));
    // An `async` frame extends nothing and dispatches nothing: it is resumed by
    // the promise that owns it, which knows its type.
    //
    // A **generator** frame extends the abstract generator for its element and
    // overrides the resumption it declares. That is what lets a generator be
    // walked where it was not made: the caller has only a `Generator<T, …>`, and
    // the slot answers which body to resume. The slot is read from the abstract
    // layout rather than recomputed here, because it is numbered against the
    // class that declared it and two numberings would have to agree.
    let (base, methods) = generator.map_or_else(
        || (None, super::DispatchMethods::new()),
        |frame| {
            let methods = resume_slot(layouts, frame.declared)
                .map(|slot| (slot, resume_name.clone()))
                .into_iter()
                .collect();
            (Some(frame.declared), methods)
        },
    );
    let prefix = frame_prefix(func, layouts, mode)?;
    let layout = Layout {
        types: vec![frame_id],
        name: frame_name,
        interfaces: Vec::new(),
        fields: frame_fields(func, &spilled, mode, prefix),
        methods,
        base,
    };
    let entry = entry_function(func, &frame_ty, &resume_name, &slot_of, mode);
    let in_hand = InHand {
        settled,
        held: held_at(func, settled),
    };
    let resume = resume_function(
        func,
        &frame_ty,
        &resume_name,
        &slot_of,
        &points,
        mode,
        &in_hand,
    );
    Ok(Rewritten {
        entry,
        resume,
        layout,
    })
}

/// A small arena builder, so the two generated functions can append values
/// without renumbering the ones the original body already uses.
struct Build {
    values: Vec<Op>,
    ops: Vec<ValueId>,
    origin: super::Origin,
}

impl Build {
    fn push(&mut self, kind: OpKind, ty: HirType) -> ValueId {
        let id = ValueId(u32::try_from(self.values.len()).unwrap_or(u32::MAX));
        self.values.push(Op {
            kind,
            ty,
            origin: self.origin.clone(),
        });
        self.ops.push(id);
        id
    }

    fn constant(&mut self, value: i64) -> ValueId {
        self.push(
            OpKind::ConstInt(i128::from(value)),
            HirType::Int {
                bits: 32,
                signed: true,
            },
        )
    }

    fn set(&mut self, frame: ValueId, field: u32, value: ValueId) {
        self.push(
            OpKind::FieldSet {
                object: frame,
                field,
                value,
            },
            HirType::Void,
        );
    }

    fn get(&mut self, frame: ValueId, field: u32, ty: HirType) -> ValueId {
        self.push(
            OpKind::FieldGet {
                object: frame,
                field,
            },
            ty,
        )
    }
}

/// The promise one step of an async generator settles.
///
/// `Promise<f64>`, carrying `done` as `0` or `1`.
///
/// The *element* does not ride this promise. It is left in `yielded`, where a
/// synchronous generator leaves it and where the walk already reads it from, so
/// nothing is allocated per element here either.
pub(super) fn step_promise() -> HirType {
    HirType::Managed(ManagedType::Promise(Box::new(HirType::Float { bits: 64 })))
}

/// Settle the step in progress as *done*.
fn settle_finished_step(build: &mut Build, frame: ValueId, mode: Mode) {
    let Some(slot) = mode.result() else {
        return;
    };
    let promise = build.get(frame, slot, step_promise());
    let flag = build.push(OpKind::ConstFloat(1.0), HirType::Float { bits: 64 });
    build.push(
        OpKind::Call {
            callee: super::Callee::External("nts_promise_fulfill_number".to_owned()),
            args: vec![promise, flag],
            frame: None,
        },
        HirType::Void,
    );
}

/// `f(args)`: make the frame, fill it, start the machine, hand back the promise.
///
/// The body it replaces is gone entirely -- it lives in the resume function
/// now. What is left is the part a caller sees, which is synchronous: a
/// promise, immediately, whether or not the work behind it has finished.
fn entry_function(
    func: &Func,
    frame_ty: &HirType,
    resume: &str,
    slot_of: &rustc_hash::FxHashMap<ValueId, u32>,
    mode: Mode,
) -> Func {
    let mut build = Build {
        values: Vec::new(),
        ops: Vec::new(),
        origin: func.origin.clone(),
    };
    let mut params = Vec::new();
    for (at, param) in func.params.iter().enumerate() {
        let value = build.push(
            OpKind::Param(u32::try_from(at).unwrap_or(0)),
            param.ty.clone(),
        );
        params.push((value, param.clone()));
    }
    // `frame: false` -- on the heap, and that is the point. The whole reason
    // this object exists is to outlive the C frame that made it.
    let frame = build.push(
        OpKind::ObjectNew {
            frame: false,
            region: None,
        },
        frame_ty.clone(),
    );
    let zero = build.constant(0);
    build.set(frame, FIELD_STATE, zero);

    if matches!(mode, Mode::Async { .. }) {
        let promise = build.push(
            OpKind::Call {
                callee: super::Callee::External("nts_promise_new".to_owned()),
                args: Vec::new(),
                frame: None,
            },
            func.return_type.clone(),
        );
        build.set(frame, FIELD_RESULT, promise);
    }
    for (value, param) in &params {
        let Some(slot) = slot_of.get(&find_param(func, &param.name)).copied() else {
            continue;
        };
        build.set(frame, slot, *value);
    }

    // The resume *consumes* a reference to the frame: it either finishes and
    // gives it back, or suspends and leaves it with the runtime, which holds it
    // until the resumption runs. So every caller provides one, and this is the
    // first caller.
    //
    // Without it the frame was released here -- `hir::rc` gives back what the
    // allocation above took -- while a pending reaction still pointed at it,
    // and the resumption ran on freed memory. Invisible under a provider that
    // frees nothing, which is every provider this was ever tested under.
    //
    // A generator does none of this. Calling one runs *nothing*: the body does
    // not start until the first `next`, which is the walk's first step. So the
    // frame is handed straight back, owned by whoever asked for it, and the
    // resumption borrows it from them on every step -- which is why the
    // generator's resumption does not give it back the way the `async` one
    // does.
    let handed_back = match mode {
        Mode::Async { .. } => {
            build.push(OpKind::Retain(frame), HirType::Void);
            build.push(
                OpKind::Call {
                    callee: super::Callee::Direct(resume.to_owned()),
                    args: vec![frame],
                    frame: None,
                },
                HirType::Void,
            );
            build.get(frame, FIELD_RESULT, func.return_type.clone())
        }
        Mode::Generator | Mode::AsyncGenerator { .. } => frame,
    };

    Func {
        name: func.name.clone(),
        params: func.params.clone(),
        return_type: func.return_type.clone(),
        values: build.values,
        blocks: vec![super::Block {
            params: Vec::new(),
            ops: build.ops,
            terminator: Terminator::Return(Some(handed_back)),
        }],
        origin: func.origin.clone(),
        exported: func.exported,
        raises: false,
        initializes_receiver: false,
        abstract_declaration: false,
        async_result: None,
        frame: None,
        obligations: Vec::new(),
        exact: rustc_hash::FxHashMap::default(),
        written_return: None,
        result_absent: crate::hir::Absent::Impossible,
        validation: None,
        written_return_elements: Vec::new(),
    }
}

/// Reload one spilled value, as its own SSA name.
///
/// A load per use rather than one at the top of the function: two loads of the
/// same slot are two values, so nothing is defined twice, and a use that the
/// suspension never reaches costs nothing.
fn reload(
    build: &mut Build,
    frame: ValueId,
    slot_of: &rustc_hash::FxHashMap<ValueId, u32>,
    value: ValueId,
) -> ValueId {
    let Some(slot) = slot_of.get(&value).copied() else {
        return value;
    };
    let ty = build.values[value.0 as usize].ty.clone();
    build.get(frame, slot, ty)
}

/// Copy one operation across, reloading whatever it reads from the frame.
///
/// The loads are emitted *before* the operation that needs them and the
/// substitution is a plain lookup, rather than allocating inside
/// [`super::simplify::substitute`] -- which takes a `Fn` precisely so that a
/// substitution cannot quietly have effects.
fn carry(
    build: &mut Build,
    frame: ValueId,
    slot_of: &rustc_hash::FxHashMap<ValueId, u32>,
    original: ValueId,
) {
    let kind = build.values[original.0 as usize].kind.clone();
    let mut loaded: rustc_hash::FxHashMap<ValueId, ValueId> = rustc_hash::FxHashMap::default();
    for operand in super::operands_of(&kind) {
        if slot_of.contains_key(&operand) && !loaded.contains_key(&operand) {
            let value = reload(build, frame, slot_of, operand);
            loaded.insert(operand, value);
        }
    }
    let mut kind = kind;
    super::simplify::substitute(&mut kind, |v| loaded.get(&v).copied().unwrap_or(v));
    build.values[original.0 as usize].kind = kind;
    build.ops.push(original);
    // And if this value itself has to survive a suspension, it is written to
    // the frame the moment it exists. Without this the loads on the far side
    // read whatever the field was left holding, which is a plausible-looking
    // number rather than an obvious one.
    if let Some(slot) = slot_of.get(&original).copied() {
        build.set(frame, slot, original);
    }
}

/// The parameter value for a name, in the original body.
fn find_param(func: &Func, name: &str) -> ValueId {
    for (at, param) in func.params.iter().enumerate() {
        if param.name != name {
            continue;
        }
        for (value, op) in func.values.iter().enumerate() {
            if matches!(op.kind, OpKind::Param(slot) if slot as usize == at) {
                return ValueId(u32::try_from(value).unwrap_or(0));
            }
        }
    }
    ValueId(0)
}

/// The abstract generator's resumption selector.
///
/// Asked of the layout rather than of the hierarchy that numbered it, because
/// this pass runs after lowering and the hierarchy is gone by then — and because
/// the answer is a property of the class that declared the method, which is
/// exactly what a layout is. A generator whose abstract layout is missing gets
/// an empty table and no override, which leaves the frame dispatching nothing
/// and the walk falling back to the direct call it would have made anyway.
fn resume_slot(layouts: &[Layout], declared: super::TypeId) -> Option<u32> {
    layouts
        .iter()
        .find(|layout| layout.types.contains(&declared))
        .and_then(|layout| layout.methods.keys().next().copied())
}

/// Which resumption point the body left off at.
///
/// The first field of every suspended frame, async and generator alike, so that
/// the two cannot drift into disagreeing about its width or its name.
/// Internal frame slots are not source properties. Parameters retain their
/// ordinary source keys; these keys cannot be authored as private identifiers.
#[derive(Debug, Clone, Copy)]
pub enum FrameField {
    State,
    Yielded,
    Awaited,
    Result,
    /// What the request being served sent: `next(v)`'s value, `throw`'s reason.
    Sent,
    /// Which of the three it is ([`REQUEST_NEXT`] and its neighbours).
    Kind,
    /// The first request made while another was being served, and the last.
    Head,
    Tail,
    /// The request after one, in that queue.
    Next,
    Spill(usize),
}
impl FrameField {
    #[must_use]
    pub fn key(self) -> nts_semantic_schema::PropertyKey {
        let name = match self {
            Self::State => "@frame:state".to_owned(),
            Self::Yielded => "@frame:yielded".to_owned(),
            Self::Awaited => "@frame:awaited".to_owned(),
            Self::Result => "@frame:result".to_owned(),
            Self::Sent => "@frame:sent".to_owned(),
            Self::Kind => "@frame:kind".to_owned(),
            Self::Head => "@frame:head".to_owned(),
            Self::Tail => "@frame:tail".to_owned(),
            Self::Next => "@frame:next".to_owned(),
            Self::Spill(index) => format!("@frame:held{index}"),
        };
        nts_semantic_schema::PropertyKey::Private(name)
    }
}

fn state_field() -> Field {
    Field {
        name: FrameField::State.key(),
        ty: HirType::Int {
            bits: 32,
            signed: true,
        },
        readonly: false,
        declared_by: None,
        written: None,
    }
}

/// The fields every generator frame begins with — and the whole of the
/// **abstract generator**'s layout.
///
/// Two, and the second is the element. There is no `done` field: the resumption
/// *returns* done, to a caller that is still there to read it, so storing it as
/// well would be a second copy of one fact.
///
/// Public, and the reason is the whole of why a generator can be a parameter.
/// `Generator<T, …>` is laid out as exactly this, and a frame is laid out as
/// this **followed by** its parameters and spills — so every frame that yields
/// `T` begins with the class it extends, and reaching a parameter declared as
/// one needs no cast to relate. That only holds while one function builds both,
/// which is why the abstract layout does not build its own copy of these two
/// fields: [`super::Layout::same_shape`] compares a base and would let two
/// layouts that disagree merge, and the disagreement would be invisible until a
/// `getfield` resolved against the wrong one.
/// The representation a generator's `yielded` slot takes for an element type.
///
/// **A generator that yields nothing still needs a slot.** `function* g() {}`
/// is ordinary JavaScript — it returns an iterator that is immediately done —
/// and the checker types its element `never`. Nothing can fill the slot, and a
/// layout has a fixed shape, so the slot exists and has to have a width.
///
/// **An element that is only ever `undefined` is not that**: `function* g()
/// { yield; }` and `Generator<void, …>` hand a walk an `undefined` it can read,
/// so their slot is erased, the one representation that holds it -- the answer
/// every other slot gives (`representations::in_a_slot`).
///
/// **One derivation, because the element has four and they must agree.** A
/// placeholder applied to fewer than all of them is a store and a load that
/// disagree, which is exactly how the first attempt at this failed:
///
/// ```text
///   representation_within      whether `Generator<T>` represents at all
///   begin_generator            the concrete frame's slot
///   generator_element          the read out of the frame
///   abstract_generator_layout  the `Generator<…>` a frame extends
/// ```
///
/// Patching two of them gave `BrokenBase { layout: "silent#frame", base:
/// "Generator0" }` and patching one gave `StoreType { expected: Int { bits: 32
/// }, found: Float { bits: 64 } }`. The fifth caller is
/// `provided_iterator_layout`, whose `value` slot receives what this slot
/// holds — `generator_next` copies one into the other, so a different
/// placeholder there would be the same disagreement one type further out.
///
/// The placeholder is sound because nothing can read it. `refuse_unguarded_iterator_value`
/// permits a `.value` read only where the checker has ruled the finished arm
/// out, and for an uninhabited element that narrowing gives a value of type
/// `never`, which no program can then use.
#[must_use]
pub fn yielded_slot(element: HirType) -> HirType {
    match element {
        HirType::Void => HirType::Erased,
        HirType::Never => HirType::NUMBER,
        element => element,
    }
}

#[must_use]
pub fn generator_prefix(yields: &HirType) -> Vec<Field> {
    vec![
        state_field(),
        Field {
            name: FrameField::Yielded.key(),
            ty: yields.clone(),
            readonly: false,
            declared_by: None,
            written: None,
        },
    ]
}

/// The prefix an **async** generator's frame begins with.
///
/// `generator_prefix`, then `awaited`, then `result`. Public and used by both
/// halves on purpose: [`frame_fields`] builds the concrete frame from it and
/// the lowering builds the abstract `AsyncGenerator<T, …>` class from it, and
/// the two must agree about *four* fields rather than two.
///
/// They did not, and the failure is worth keeping: the abstract class carried
/// only `generator_prefix`, so an async generator reaching a walk as a
/// **parameter** -- typed as the abstract class, the commonest spelling in the
/// corpus -- had the step's promise written at slot 3 of a two-field layout.
/// `NTS2006 a field index outside its layout`, from the backend, on the two
/// arms that dispatch and on neither of the arms that call directly.
#[must_use]
pub fn async_generator_prefix(yields: &HirType) -> Vec<Field> {
    let mut fields = generator_prefix(yields);
    fields.push(Field {
        name: FrameField::Awaited.key(),
        ty: HirType::Managed(ManagedType::Promise(Box::new(HirType::Void))),
        readonly: false,
        declared_by: None,
        written: None,
    });
    fields.push(Field {
        name: FrameField::Result.key(),
        ty: step_promise(),
        readonly: false,
        declared_by: None,
        written: None,
    });
    fields
}

/// What a queued async generator was asked for: `next`, `return` or `throw`.
pub const REQUEST_NEXT: i32 = 0;
pub const REQUEST_RETURN: i32 = 1;
pub const REQUEST_THROW: i32 = 2;

/// A queued async generator's own fields, by number: `sent` is where the
/// others keep the element, which travels in the request's `IteratorResult`
/// here, and `result` is [`FIELD_STEP_RESULT`].
pub const FIELD_SENT: u32 = 1;
pub const FIELD_KIND: u32 = 4;
pub const FIELD_HEAD: u32 = 5;
pub const FIELD_TAIL: u32 = 6;

/// A waiting request's fields.
pub const REQUEST_FIELD_NEXT: u32 = 0;
pub const REQUEST_FIELD_KIND: u32 = 1;
pub const REQUEST_FIELD_SENT: u32 = 2;
pub const REQUEST_FIELD_PROMISE: u32 = 3;

const I32: HirType = HirType::Int {
    bits: 32,
    signed: true,
};

fn frame_field(name: FrameField, ty: HirType) -> Field {
    Field {
        name: name.key(),
        ty,
        readonly: false,
        declared_by: None,
        written: None,
    }
}

/// The prefix of an async generator the program steps **by hand**, and the
/// whole of its abstract class's layout.
///
/// The specification's generator answers each `next()`, `return()` and
/// `throw()` with a promise of its own and serves them in the order they were
/// made. The request being served is the frame's own three fields -- `kind`,
/// `sent` and `result`, whose null says the generator is idle -- so a
/// generator stepped one request at a time queues nothing. One asked while it
/// is still busy waits in a list from `head` to `tail`
/// ([`queued_request_fields`]).
///
/// `state` first, as everywhere, and `result` and `awaited` where every async
/// generator keeps them.
#[must_use]
pub fn queued_generator_prefix(promise: &HirType, request: TypeId) -> Vec<Field> {
    let request = HirType::Managed(ManagedType::Object(request));
    vec![
        state_field(),
        frame_field(FrameField::Sent, HirType::Erased),
        frame_field(
            FrameField::Awaited,
            HirType::Managed(ManagedType::Promise(Box::new(HirType::Void))),
        ),
        frame_field(FrameField::Result, promise.clone()),
        frame_field(FrameField::Kind, I32),
        frame_field(FrameField::Head, request.clone()),
        frame_field(FrameField::Tail, request),
    ]
}

/// A request waiting for the ones before it: the next one, what it asks, what
/// it sends and the promise it was answered with.
#[must_use]
pub fn queued_request_fields(promise: &HirType, request: TypeId) -> Vec<Field> {
    vec![
        frame_field(
            FrameField::Next,
            HirType::Managed(ManagedType::Object(request)),
        ),
        frame_field(FrameField::Kind, I32),
        frame_field(FrameField::Sent, HirType::Erased),
        frame_field(FrameField::Result, promise.clone()),
    ]
}

/// The frame's fields: the fixed three, then one per parameter, then one for
/// every value that has to survive a suspension.
///
/// Parameters are unconditional even when nothing reads them after a
/// suspension. In the resume function they are not parameters at all -- its one
/// argument is the frame -- so code *before* the first suspension has nowhere
/// else to read them from.
fn frame_fields(func: &Func, spilled: &[ValueId], mode: Mode, prefix: Vec<Field>) -> Vec<Field> {
    let mut fields = match mode {
        Mode::Async { awaits } => {
            let mut fields = vec![
                state_field(),
                Field {
                    name: FrameField::Result.key(),
                    ty: func.return_type.clone(),
                    readonly: false,
                    declared_by: None,
                    written: None,
                },
            ];
            if awaits {
                fields.push(Field {
                    name: FrameField::Awaited.key(),
                    // Whatever was most recently awaited. The payload varies
                    // between suspension points, and the *reader* knows which it
                    // is because the resume block was generated beside the
                    // `await` that set it.
                    ty: HirType::Managed(ManagedType::Promise(Box::new(HirType::Void))),
                    readonly: false,
                    declared_by: None,
                    written: None,
                });
            }
            fields
        }
        // The class the frame extends, unchanged and **first**, so that class's
        // layout is a structural prefix of this one: a walk holding only a
        // `Generator<T, …>` reads its fields by number off whichever frame
        // arrives.
        Mode::Generator | Mode::AsyncGenerator { .. } => prefix,
    };
    for param in &func.params {
        fields.push(Field {
            name: (param.name.clone()).into(),
            ty: param.ty.clone(),
            readonly: false,
            declared_by: None,
            written: None,
        });
    }
    for (at, value) in spilled.iter().enumerate() {
        fields.push(Field {
            // Named by position rather than by anything in the source: these
            // are SSA values, and most were never a name anyone wrote.
            name: FrameField::Spill(at).key(),
            ty: func.values[value.0 as usize].ty.clone(),
            readonly: false,
            declared_by: None,
            written: None,
        });
    }
    fields
}

/// `f__resume(frame)`: the body, entered at whichever state it left off in.
///
/// It returns nothing. What the original body returned was the promise, and the
/// promise is in the frame — a resumption has no caller to hand anything to,
/// because the caller left long ago.
///
/// Each original block is cut into segments at its `await`s. Segment zero keeps
/// the block's parameters and is reached the ordinary way; every later segment
/// is reached only from the dispatch, which is why everything live at one has
/// to be in the frame rather than in a block parameter.
#[expect(clippy::too_many_lines, reason = "over 100 lines once formatted")]
fn resume_function(
    func: &Func,
    frame_ty: &HirType,
    name: &str,
    slot_of: &rustc_hash::FxHashMap<ValueId, u32>,
    points: &[(usize, usize, ValueId)],
    mode: Mode,
    awaits: &InHand<'_>,
) -> Func {
    let settled = awaits.settled;
    // The function's own frame is what the resumption is handed, as value zero.
    let shift = |value: ValueId| {
        if is_own_frame(func, value) {
            ValueId(0)
        } else {
            resume_value(value)
        }
    };
    let values = shifted_arena(func, frame_ty, mode.fixed());
    let moved: rustc_hash::FxHashMap<ValueId, u32> = slot_of
        .iter()
        .map(|(value, slot)| (shift(*value), *slot))
        .collect();
    let slot_of = &moved;
    let frame = ValueId(0);
    let mut build = Build {
        values,
        ops: Vec::new(),
        origin: func.origin.clone(),
    };

    // Whether anything still needs the shared exit: an `await` whose rejection
    // the lowering did not give a handler.
    // A settled await cannot be rejected, so it needs no exit.
    let shared_exit = mode.settles()
        && points.iter().any(|(_, _, value)| {
            !settled.contains(value)
                && matches!(
                    &func.values[value.0 as usize].kind,
                    OpKind::Await {
                        rejects_to: None,
                        ..
                    }
                )
        });
    let (base, starts) = segment_layout(func, points, shared_exit, settled);
    let mut body: Vec<super::Block> = Vec::new();
    let mut resume_at: Vec<super::BlockId> = vec![super::BlockId(starts[0])];
    let tracks_execution = func
        .frame
        .as_ref()
        .is_some_and(|frame| frame.receives_throw);

    for (index, block) in func.blocks.iter().enumerate() {
        if index == 0 && tracks_execution {
            mark_executing(&mut build, frame);
        }
        let mut params: Vec<ValueId> = block.params.iter().map(|value| shift(*value)).collect();
        // A block parameter that has to survive a suspension is stored the
        // moment the block is entered: it has no defining operation to put a
        // store after.
        for value in &params {
            if let Some(slot) = slot_of.get(value).copied() {
                build.set(frame, slot, *value);
            }
        }
        let mut from = 0usize;
        loop {
            let next = points
                .iter()
                .find(|(at, op, _)| *at == index && *op >= from)
                .map(|(_, op, value)| (*op, shift(*value)));
            let stop = next.map_or(block.ops.len(), |(op, _)| op);
            for original in &block.ops[from..stop] {
                if is_own_frame(func, *original) {
                    continue;
                }
                let original = shift(*original);
                // A parameter and the result promise are computed once, in the
                // entry function, and stored. Replaying their definitions here
                // allocated a fresh promise on every resumption.
                if entry_owned(func, slot_of, original, mode) {
                    continue;
                }
                carry(&mut build, frame, slot_of, original);
            }
            let Some((op, awaited)) = next else {
                let uncaught = ordinary_generator_raise(func, &block.terminator, mode);
                let terminator = retarget(&block.terminator, &starts, shift);
                let terminator = complete_generator(&mut build, frame, terminator, mode, uncaught);
                // A terminator reads values too, and a jump's arguments are the
                // easiest to forget: a loop's counter is a block parameter of
                // the header, and a segment reached only from the dispatch is
                // dominated by nothing that defines it. The verifier caught
                // exactly that -- `jump b7(%15, %7)` where `%7` was the header's
                // parameter -- which is the argument for having a verifier.
                let terminator = reload_terminator(&mut build, frame, slot_of, terminator);
                body.push(super::Block {
                    params: std::mem::take(&mut params),
                    ops: std::mem::take(&mut build.ops),
                    terminator,
                });
                break;
            };
            let marker = i64::try_from(resume_at.len()).unwrap_or(0);
            let in_hand = settled.contains(&ValueId(awaited.0 - 1));
            let clears = awaits.held.contains(&ValueId(awaited.0 - 1));
            let paused = pause(
                &mut build,
                frame,
                slot_of,
                (awaited, in_hand, clears),
                name,
                marker,
                mode,
            );
            body.push(super::Block {
                params: std::mem::take(&mut params),
                ops: std::mem::take(&mut build.ops),
                terminator: paused,
            });
            let landing = base + u32::try_from(body.len()).unwrap_or(0);
            resume_at.push(super::BlockId(landing));
            // A `yield`'s continuation handles its own return or throw request.
            // An `await` needs the rejection edge below, before reading a value
            // out of the promise.
            //
            // **Asked of the suspension rather than of the mode**, which is the
            // difference an async generator makes: it has both kinds in one
            // function, so "does this one need a rejection test" stopped being
            // a property of the function the moment `await` and `yield` could
            // appear in the same body.
            if matches!(build.values[awaited.0 as usize].kind, OpKind::Yield { .. }) {
                read_yield_state(&mut build, frame, awaited, slot_of);
                if tracks_execution {
                    mark_executing(&mut build, frame);
                }
                from = op + 1;
                continue;
            }
            // A value in hand lands straight back in the body as well: it
            // cannot be rejected, so there is nothing to test before reading
            // it out of the frame, where its definition left it.
            if in_hand {
                read_in_hand(&mut build, frame, awaited, slot_of);
                from = op + 1;
                continue;
            }
            // The dispatch lands here rather than on the payload read. A
            // rejected promise holds a reason and no value, so both readers
            // assert -- `await` of one aborted the program, which is the
            // failure mode a test that only awaits successes never sees.
            //
            // Where the rejection goes. The shared block rejects this
            // function's own promise, which is the whole of what a rejection
            // could do before `try`/`catch` spanned an `await`.
            //
            // With a handler it is an ordinary jump into that handler, and the
            // arguments were settled at the lowering -- see `hir::Rejection`.
            // They are *reloaded* here because a value defined before the
            // suspension lives in the frame by now, which is the same thing
            // every other operand in a resumption gets.
            // A caught reason is read only on the rejected branch. Computing
            // caught_edge's operands here would read the reason of a
            // fulfilled promise before rejection_check can distinguish it.
            //
            // An uncaught rejection goes to `base - 1`, immediately after the
            // dispatch chain, which is what `segment_layout` reserved the extra
            // block for. A generator has no such block: a `yield` cannot
            // reject, and neither has a function whose every `await` is caught.
            let caught = matches!(
                &build.values[awaited.0 as usize].kind,
                OpKind::Await {
                    rejects_to: Some(_),
                    ..
                }
            );
            body.push(rejection_check(
                &mut build,
                frame,
                std::mem::take(&mut params),
                (
                    super::BlockId(if caught {
                        landing + 1
                    } else {
                        base.saturating_sub(1)
                    }),
                    Vec::new(),
                ),
                super::BlockId(landing + 1 + u32::from(caught)),
            ));
            body.extend(caught_edge(&mut build, frame, slot_of, &starts, awaited));
            read_settled(&mut build, frame, awaited, slot_of);
            from = op + 1;
        }
    }

    let abrupt = abrupt_states(func, points);
    let mut blocks = dispatch_chain(&mut build, frame, &resume_at, &abrupt, mode);
    if shared_exit {
        blocks.push(rejection_exit(&mut build, frame, mode));
    }
    blocks.extend(body);
    // Every mode whose resumption can hand the frame to the runtime gives it
    // back at the exits that do not. For an async generator that includes each
    // `yield`: the walk retained for this step, the step is over, and the
    // reference goes back with the answer.
    if mode.settles() {
        give_the_frame_back(&mut build, &mut blocks, frame, &func.origin);
    }
    assembled_resume(name, func, frame_ty.clone(), build, blocks, mode)
}

fn ordinary_generator_raise(func: &Func, terminator: &Terminator, mode: Mode) -> bool {
    matches!(mode, Mode::Generator)
        && !func.raises
        && matches!(terminator, Terminator::Return(Some(value))
            if func.value(*value).origin.generated
                == Some(nts_semantic_schema::GeneratedReason::ExceptionCleanup))
}

/// Finish a generator exactly once; later resumptions observe completed state.
/// As with for...of, the return payload is discarded and only done is reported.
/// An async generator's body has settled the step already, where it ended.
fn complete_generator(
    build: &mut Build,
    frame: ValueId,
    terminator: Terminator,
    mode: Mode,
    uncaught: bool,
) -> Terminator {
    if matches!(mode, Mode::Async { .. }) || !matches!(terminator, Terminator::Return(_)) {
        return terminator;
    }
    let completed = build.constant(-1);
    build.set(frame, FIELD_STATE, completed);
    if uncaught {
        return uncaught_generator_exit(build);
    }
    match mode {
        Mode::Generator => {
            let done = build.push(OpKind::ConstBool(true), HirType::Bool);
            Terminator::Return(Some(done))
        }
        Mode::AsyncGenerator { .. } => Terminator::Return(None),
        Mode::Async { .. } => unreachable!("async returns are unchanged"),
    }
}

fn uncaught_generator_exit(build: &mut Build) -> Terminator {
    let thrown = build.push(
        OpKind::Call {
            callee: Callee::External("nts_raise_take".to_owned()),
            args: Vec::new(),
            frame: None,
        },
        HirType::Erased,
    );
    let detail = build.push(OpKind::ConstNull, HirType::Managed(ManagedType::String));
    build.push(
        OpKind::Call {
            callee: Callee::External("nts_uncaught".to_owned()),
            args: vec![thrown, detail],
            frame: None,
        },
        HirType::Void,
    );
    Terminator::Unreachable
}

/// Stop here, and say how to be started again.
///
/// The two protocols in one function because they are the same three steps in
/// the same order -- put what the far side needs in the frame, write the state
/// to come back to, leave. What differs is the third: an `await` leaves a
/// subscription and returns to nobody, and a `yield` returns *not done* to the
/// caller, which **is** the suspension.
fn pause(
    build: &mut Build,
    frame: ValueId,
    slot_of: &rustc_hash::FxHashMap<ValueId, u32>,
    (stopping, in_hand, clears): (ValueId, bool, bool),
    resume: &str,
    marker: i64,
    mode: Mode,
) -> Terminator {
    match build.values[stopping.0 as usize].kind.clone() {
        // The value is in its frame slot already, stored where it was made
        // (`carry`); only the state and the resumption are left to write.
        OpKind::Await { .. } if in_hand => {
            // A frame that also waits on promises keeps the last one in
            // `awaited` until something overwrites it; where one of those can
            // have run before this suspension, which waits on none, it gives
            // that promise back now rather than carry it through a turn that
            // never reads it (`held_at`).
            if let Some(slot) = mode.awaited().filter(|_| clears) {
                let none = build.push(
                    OpKind::ConstNull,
                    HirType::Managed(ManagedType::Promise(Box::new(HirType::Void))),
                );
                build.set(frame, slot, none);
            }
            let marker = build.constant(marker);
            build.set(frame, FIELD_STATE, marker);
            build.push(
                OpKind::Suspend {
                    promise: None,
                    frame,
                    resume: resume.to_owned(),
                    shared: false,
                },
                HirType::Void,
            );
            Terminator::Return(None)
        }
        OpKind::Await { promise, .. } => {
            let promise = reload(build, frame, slot_of, promise);
            let Some(slot) = mode.awaited() else {
                unreachable!("a generator that awaits is an async generator");
            };
            build.set(frame, slot, promise);
            let marker = build.constant(marker);
            build.set(frame, FIELD_STATE, marker);
            build.push(
                OpKind::Suspend {
                    promise: Some(promise),
                    frame,
                    resume: resume.to_owned(),
                    shared: false,
                },
                HirType::Void,
            );
            Terminator::Return(None)
        }
        OpKind::Yield { value } => {
            if let Some(value) = value {
                let value = reload(build, frame, slot_of, value);
                build.set(frame, FIELD_YIELDED, value);
            }
            let marker = build.constant(marker);
            build.set(frame, FIELD_STATE, marker);
            if matches!(mode, Mode::AsyncGenerator { .. }) {
                // Nobody is standing here to be answered: whoever asked holds
                // this step's promise, which the body settled before it stopped.
                return Terminator::Return(None);
            }
            let unfinished = build.push(OpKind::ConstBool(false), HirType::Bool);
            Terminator::Return(Some(unfinished))
        }
        _ => unreachable!("`suspensions` returns awaits and yields"),
    }
}

/// The resumption, as a function.
///
/// One parameter and no result: everything it reads is in the frame and
/// everything it produces goes into the frame's promise. Not exported: it is
/// reached through the subscription the suspension left behind -- except a
/// published generator's, which the generated header's `<name>_next` calls
/// by name, and which is therefore public all the same
/// (`nts_codegen_common::symbols::is_public`).
fn assembled_resume(
    name: &str,
    func: &Func,
    frame_ty: HirType,
    build: Build,
    blocks: Vec<super::Block>,
    mode: Mode,
) -> Func {
    Func {
        name: name.to_owned(),
        params: vec![super::Param {
            name: "frame".to_owned(),
            // A receiver is not a declared parameter.
            shape: super::ParamShape::Ordinary,
            ty: frame_ty,
            origin: func.origin.clone(),
            known: super::facts::Facts::TOP,
            written: None,
        }],
        // A generator's resumption answers *done*, which is the whole of what
        // the walk needs to decide whether to go round again; the element it
        // left in the frame.
        return_type: match mode {
            Mode::Async { .. } | Mode::AsyncGenerator { .. } => HirType::Void,
            Mode::Generator => HirType::Bool,
        },
        values: build.values,
        blocks,
        origin: func.origin.clone(),
        exported: false,
        raises: false,
        initializes_receiver: false,
        abstract_declaration: false,
        async_result: None,
        frame: None,
        obligations: Vec::new(),
        exact: rustc_hash::FxHashMap::default(),
        written_return: None,
        result_absent: crate::hir::Absent::Impossible,
        validation: None,
        written_return_elements: Vec::new(),
    }
}

/// Give the frame back at every exit that is *finishing*, and at none that
/// is pausing. A block whose last operation is the suspension is handing the
/// frame to the runtime and its reference with it; every other `return` is
/// the end of the resumption, and the reference it was called with dies
/// there.
///
/// `hir::rc` does not do this: the frame is a *parameter*, and a parameter
/// is borrowed by that pass's convention. It is borrowed from whoever
/// provided the reference, which is exactly what makes giving it back here
/// correct rather than double.
fn give_the_frame_back(
    build: &mut Build,
    blocks: &mut [super::Block],
    frame: super::ValueId,
    origin: &nts_semantic_schema::Origin,
) {
    for block in blocks.iter_mut() {
        if !matches!(block.terminator, Terminator::Return(_)) {
            continue;
        }
        let pausing = block.ops.last().is_some_and(|last| {
            matches!(
                build.values[last.0 as usize].kind,
                OpKind::Suspend { shared: false, .. }
            )
        });
        if pausing {
            continue;
        }
        let id = super::ValueId(u32::try_from(build.values.len()).unwrap_or(u32::MAX));
        build.values.push(super::Op {
            kind: OpKind::Release(frame),
            ty: HirType::Void,
            origin: origin.clone(),
        });
        block.ops.push(id);
    }
}

/// Where each original block's first segment lands, and where the body starts.
///
/// The dispatch takes the front of the block list: one block per state, plus
/// one nothing reaches so the last test has somewhere to send a state that
/// cannot happen. Everything after that is the body, a block per segment.
fn segment_layout(
    func: &Func,
    points: &[(usize, usize, ValueId)],
    shared_exit: bool,
    settled: &rustc_hash::FxHashSet<ValueId>,
) -> (u32, Vec<u32>) {
    // The dispatch chain, then one block the whole function shares for
    // propagating a rejection, then the body. A generator has no rejection
    // block and no landing block per suspension, for the same reason: nothing
    // resumes it with a failure.
    // A landing block per suspension, for every async function. The *shared*
    // rejection exit is separate and is reserved only when something reaches
    // it: with `try`/`catch` across an `await`, a function all of whose awaits
    // are inside a handler has no path to it, and a block with no predecessors
    // is one the verifier rejects -- `Unreachable { block: BlockId(3) }`, from
    // the first program that caught its own rejection.
    // Two different things wear the name `shared` here and only one of them is
    // conditional. Every async function needs a *landing* block per suspension,
    // which is what the count below adds; the **shared rejection exit** is one
    // block for the whole function and is reserved only when something reaches
    // it. Spending one `shared` on both took a block away from every generator
    // and broke `tests/programs/generators`, which is what the corpus is for.
    // **Per suspension point, not per function.** An `await` needs two blocks
    // -- the segment that suspends and the one the dispatch lands on, which
    // tests for a rejection before anything reads a payload -- and a `yield`
    // needs only the first. That was a property of the *mode* until an async
    // generator could hold both kinds, and counting it per mode would hand an
    // async generator two blocks for every `yield` and leave the block indices
    // one short per await, which is a jump to the wrong segment rather than an
    // error.
    // A caught await additionally needs its rejected-edge operand block, so
    // neither the reason nor a handler's frame reload runs on fulfillment.
    // A settled await is one block, as a `yield` is: nothing rejects it.
    let blocks_for = |value: ValueId| match &func.values[value.0 as usize].kind {
        OpKind::Await { .. } if settled.contains(&value) => 1,
        OpKind::Await { rejects_to, .. } => 2 + usize::from(rejects_to.is_some()),
        _ => 1,
    };
    let abrupt = abrupt_states(func, points).len();
    let base = u32::try_from(points.len() + 2 + abrupt + usize::from(shared_exit)).unwrap_or(0);
    let mut starts = Vec::new();
    let mut count = 0u32;
    for index in 0..func.blocks.len() {
        starts.push(base + count);
        let here: usize = points
            .iter()
            .filter(|(block, _, _)| *block == index)
            .map(|(_, _, value)| blocks_for(*value))
            .sum();
        count += u32::try_from(here + 1).unwrap_or(1);
    }
    (base, starts)
}

/// The original values, with the frame inserted in front of them.
///
/// The frame has to be value zero, because the C parameter for `params[i]` is
/// named after `ValueId(i)` -- a parameter is not a computed value, it is the
/// signature. So every original value shifts up by one, operands included.
///
/// **And an original parameter is no longer a parameter.** The resume
/// function's one parameter is the frame; the original ones are frame fields
/// from `fixed` on, which every use reloads. A copied `Param(k)` beside the
/// frame's `Param(0)` is a second definition of parameter 0 -- or of a
/// parameter the resume does not have -- and `Func::parameter_values` rightly
/// refused every generator under `--rc` for it ("a parameter has no unique
/// value definition"). So the copy says what it now is: the read of its field.
/// Nothing places it in a block; the reloads are what run.
fn resume_value(value: ValueId) -> ValueId {
    ValueId(value.0 + 1)
}

fn shifted_arena(func: &Func, frame_ty: &HirType, fixed: u32) -> Vec<Op> {
    let mut values = vec![Op {
        kind: OpKind::Param(0),
        ty: frame_ty.clone(),
        origin: func.origin.clone(),
    }];
    for op in &func.values {
        let kind = match op.kind {
            // Already in the shifted arena's terms: the frame is value zero.
            OpKind::Param(at) => OpKind::FieldGet {
                object: ValueId(0),
                field: fixed + at,
            },
            // The frame itself, which every use names directly.
            OpKind::OwnFrame => OpKind::Convert(ValueId(0)),
            ref kind => {
                let mut kind = kind.clone();
                super::simplify::substitute(&mut kind, |value| {
                    if is_own_frame(func, value) {
                        ValueId(0)
                    } else {
                        resume_value(value)
                    }
                });
                kind
            }
        };
        values.push(Op {
            kind,
            ty: op.ty.clone(),
            origin: op.origin.clone(),
        });
    }
    values
}

/// Whether the entry function owns this value's definition.
///
/// The parameters and the result promise are computed before the machine starts
/// and stored, so their defining operations are not part of the body any more.
/// Everything else that is spilled is computed *by* the body and stored right
/// after.
fn entry_owned(
    func: &Func,
    slot_of: &rustc_hash::FxHashMap<ValueId, u32>,
    value: ValueId,
    mode: Mode,
) -> bool {
    slot_of.get(&value).is_some_and(|slot| {
        (matches!(mode, Mode::Async { .. }) && *slot == FIELD_RESULT)
            || *slot < mode.fixed() + u32::try_from(func.params.len()).unwrap_or(0)
    })
}

/// Read what the promise a suspension waited on settled with.
///
/// The `await` operation itself becomes that read, so every later reference to
/// it finds the settled value with none of them rewritten.
/// The block a resumption lands on: is this a rejection or a value?
///
/// A rejected promise holds a reason and no payload, so both readers assert.
/// The test comes before anything reads, which is why the dispatch targets this
/// block rather than the payload read itself.
fn rejection_check(
    build: &mut Build,
    frame: ValueId,
    params: Vec<ValueId>,
    rejected_to: (super::BlockId, Vec<ValueId>),
    settled: super::BlockId,
) -> super::Block {
    let held = build.get(
        frame,
        FIELD_AWAITED,
        HirType::Managed(ManagedType::Promise(Box::new(HirType::Void))),
    );
    let rejected = build.push(
        OpKind::Call {
            callee: super::Callee::External("nts_promise_is_rejected".to_owned()),
            args: vec![held],
            frame: None,
        },
        HirType::Bool,
    );
    super::Block {
        params,
        ops: std::mem::take(&mut build.ops),
        terminator: Terminator::Branch {
            cond: rejected,
            then_target: rejected_to.0,
            then_args: rejected_to.1,
            else_target: settled,
            else_args: Vec::new(),
        },
    }
}

/// Where a rejected `await` jumps, and what it takes with it.
///
/// `None` where the lowering recorded no handler: the rejection then rejects
/// this function's own promise, through the shared exit.
fn caught_edge(
    build: &mut Build,
    frame: ValueId,
    slot_of: &rustc_hash::FxHashMap<ValueId, u32>,
    starts: &[u32],
    awaited: ValueId,
) -> Option<super::Block> {
    let it = rejection_of(build, awaited)?;
    let reason = read_reason(build, frame);
    let args = it
        .args
        .iter()
        .enumerate()
        .map(|(slot, value)| {
            if slot == it.reason_at {
                reason
            } else {
                // Already shifted: `rejection_of` reads the operation out of
                // `build.values`, which is the arena `shifted_arena` produced
                // with the frame in front -- and it rewrites every operand,
                // these included. Shifting again here passed the handler the
                // value *after* the one it wanted, which the verifier reported
                // as `NotDominated` because that one was defined in the segment
                // that suspended.
                reload(build, frame, slot_of, *value)
            }
        })
        .collect();
    Some(super::Block {
        params: Vec::new(),
        ops: std::mem::take(&mut build.ops),
        terminator: Terminator::Jump {
            target: super::BlockId(starts[it.handler.0 as usize]),
            args,
        },
    })
}

/// The handler a rejected `await` jumps to, where the lowering recorded one.
fn rejection_of(build: &Build, stopping: ValueId) -> Option<super::Rejection> {
    match &build.values[stopping.0 as usize].kind {
        OpKind::Await { rejects_to, .. } => rejects_to.clone(),
        _ => None,
    }
}

/// The reason a rejected promise carries, as the erased value a `catch` binds.
///
/// `catch (e)` is `unknown` in TypeScript, so there is one representation and
/// no question of which reader to call -- which is why the runtime helper for
/// this did not exist until a handler needed it. Forwarding a rejection never
/// had to name the reason.
fn read_reason(build: &mut Build, frame: ValueId) -> ValueId {
    let held = build.get(
        frame,
        FIELD_AWAITED,
        HirType::Managed(ManagedType::Promise(Box::new(HirType::Void))),
    );
    build.push(
        OpKind::Call {
            callee: super::Callee::External("nts_promise_reason".to_owned()),
            args: vec![held],
            frame: None,
        },
        HirType::Erased,
    )
}

/// The one block every resumption's rejection goes to.
///
/// Shared rather than one per suspension because it needs nothing from the
/// suspension: the awaited promise is a frame field, so this reads whichever
/// one this resumption was waiting on. With no `try`/`catch` across an `await`,
/// rejecting this function's own promise is the whole of what a rejection can
/// do.
/// The shared rejection exit.
///
/// It reads the awaited promise out of the frame rather than taking it as a
/// parameter, so every resumption can share one block: the field holds
/// whichever promise this resumption was waiting on.
///
/// **The promise it rejects is the one this mode settles**, which is not the
/// same slot in both: an `async` frame keeps it at 1 and an async generator
/// keeps the element there. Reading the constant rejected `yielded` -- a
/// `double` where a promise was wanted -- and clang said so, which is the only
/// reason it was not a pointer made of a number's bits.
fn rejection_exit(build: &mut Build, frame: ValueId, mode: Mode) -> super::Block {
    let promise = HirType::Managed(ManagedType::Promise(Box::new(HirType::Void)));
    let Some(slot) = mode.result() else {
        unreachable!("only a mode that settles a promise has a rejection exit");
    };
    let result = build.get(frame, slot, promise.clone());
    let held = build.get(frame, mode.awaited().unwrap_or(FIELD_AWAITED), promise);
    build.push(
        OpKind::Call {
            callee: super::Callee::External("nts_promise_reject_with".to_owned()),
            args: vec![result, held],
            frame: None,
        },
        HirType::Void,
    );
    super::Block {
        params: Vec::new(),
        ops: std::mem::take(&mut build.ops),
        terminator: Terminator::Return(None),
    }
}

/// The runtime helper that reads a fulfilled promise of `payload`, or `None` for
/// one that holds nothing.
///
/// One answer for every reader of a settled promise: an `await` here, and a
/// promise reaction in lowering. Two choices of reader for one payload is two
/// opinions of what the promise holds, and the runtime asserts the tag.
pub(super) fn settled_reader(payload: &HirType) -> Option<&'static str> {
    Some(match payload {
        HirType::Void => return None,
        HirType::Managed(_) => "nts_promise_reference",
        // A host's object, which the promise holds as a tagged value so its
        // pair keeps it alive (`NTS_TAG_HANDLE_HOST`), read back by unerasing.
        HirType::NativePointer(pointee) if host_handle(pointee) => "nts_promise_value",
        // A C handle, from the promise's slot for one.
        HirType::NativePointer(_) => "nts_promise_pointer",
        // `await x` with `x: unknown`, which the tag describes and no reader
        // chosen from a type can. It fell to the number arm, so every such
        // `await` read its value as a double: a number agreed by coincidence,
        // a string aborted with "read a number from a promise holding
        // something else" in C and was `typeof` "number" on the JVM.
        HirType::Erased | HirType::BigInt => "nts_promise_value",
        HirType::Bool => "nts_promise_boolean",
        _ => "nts_promise_number",
    })
}

/// The runtime payload's actual representation. `BigInt` is logically unboxed
/// but travels through the tagged promise slot as an owned immutable box.
pub(super) fn settled_storage(payload: &HirType) -> HirType {
    if read_by_unerasing(payload) {
        HirType::Erased
    } else {
        payload.clone()
    }
}

/// Whether a handle is a host's (`HostClass`), which a promise holds as a value
/// tagged `NTS_TAG_HANDLE_HOST` rather than in its slot for a C pointer.
pub(super) fn host_handle(pointee: &super::native::Pointee) -> bool {
    pointee
        .family()
        .is_some_and(super::native::Family::stack_rooted)
}

/// Whether a payload travels through the promise's tagged value and is read back
/// by unerasing: a `BigInt`'s box, and a host's handle.
fn read_by_unerasing(payload: &HirType) -> bool {
    match payload {
        HirType::BigInt => true,
        HirType::NativePointer(pointee) => host_handle(pointee),
        _ => false,
    }
}

/// The landing of an `await` of a value in hand: the `await` becomes that
/// value, read back out of the frame slot its definition was stored in.
/// Additional dispatch states for yields that run code on an abrupt resume.
fn abrupt_states(func: &Func, points: &[(usize, usize, ValueId)]) -> Vec<(i64, usize)> {
    let mut states = Vec::new();
    for (at, (_, _, value)) in points.iter().enumerate() {
        let op = &func.values[value.0 as usize];
        if !matches!(op.kind, OpKind::Yield { .. }) {
            continue;
        }
        let index = at + 1;
        let marker = i64::try_from(index).expect("suspension index fits in a state");
        if matches!(op.ty, HirType::Bool | STATE_TYPE) {
            states.push((-1 - marker, index));
        }
        if op.ty == STATE_TYPE {
            assert!(marker < i64::from(THROW_STATE));
            states.push((i64::from(THROW_STATE) + marker, index));
        }
    }
    states
}

fn mark_executing(build: &mut Build, frame: ValueId) {
    let executing = build.constant(i64::from(EXECUTING_STATE));
    build.set(frame, FIELD_STATE, executing);
}

/// A close-only yield reads whether the state is negative. A yield that can
/// also be resumed by `throw()` reads the whole state to tell the two apart.
fn read_yield_state(
    build: &mut Build,
    frame: ValueId,
    landed: ValueId,
    slot_of: &rustc_hash::FxHashMap<ValueId, u32>,
) {
    let kind = match build.values[landed.0 as usize].ty {
        STATE_TYPE => OpKind::FieldGet {
            object: frame,
            field: FIELD_STATE,
        },
        HirType::Bool => {
            let state = build.get(frame, FIELD_STATE, STATE_TYPE);
            let zero = build.constant(0);
            OpKind::Binary {
                op: super::BinOp::Lt,
                lhs: state,
                rhs: zero,
            }
        }
        _ => return,
    };
    build.values[landed.0 as usize].kind = kind;
    build.ops.push(landed);
    if let Some(slot) = slot_of.get(&landed).copied() {
        build.set(frame, slot, landed);
    }
}

fn read_in_hand(
    build: &mut Build,
    frame: ValueId,
    awaited: ValueId,
    slot_of: &rustc_hash::FxHashMap<ValueId, u32>,
) {
    let OpKind::Await { promise: value, .. } = build.values[awaited.0 as usize].kind else {
        unreachable!("a settled await is an `await`");
    };
    if build.values[value.0 as usize].ty == HirType::Void {
        return;
    }
    let held = reload(build, frame, slot_of, value);
    build.values[awaited.0 as usize].kind = OpKind::Convert(held);
    build.ops.push(awaited);
    if let Some(slot) = slot_of.get(&awaited).copied() {
        build.set(frame, slot, awaited);
    }
}

fn read_settled(
    build: &mut Build,
    frame: ValueId,
    awaited: ValueId,
    slot_of: &rustc_hash::FxHashMap<ValueId, u32>,
) {
    let held = build.get(
        frame,
        FIELD_AWAITED,
        HirType::Managed(ManagedType::Promise(Box::new(HirType::Void))),
    );
    let payload = build.values[awaited.0 as usize].ty.clone();
    // Three cases, not two. A promise that settled with *nothing* has neither
    // slot filled and both readers assert, so `await` of a `Promise<void>`
    // aborted at run time until this had an arm of its own.
    let payload = match &payload {
        // Settled with nothing. There is no value to read and nothing that can
        // reference one, so the `await` leaves no operation behind at all --
        // emitting a `void`-typed assignment gave the backend a variable it
        // never declared.
        HirType::Void => return,
        payload => payload,
    };
    // A counted handle, from the box the settle put it in: the box is the
    // payload, and the handle its one field, read as the family's root and
    // converted back to what was awaited.
    if let HirType::NativePointer(pointee) = payload
        && pointee.counting().is_some()
        && !host_handle(pointee)
        && let Some((boxed, root, _)) = pointee.family().and_then(super::native::handle_box)
    {
        let boxed_ty = HirType::Managed(ManagedType::Object(boxed));
        let lent = build.push(
            OpKind::Call {
                callee: super::Callee::External("nts_promise_reference".to_owned()),
                args: vec![held],
                frame: None,
            },
            boxed_ty.clone(),
        );
        // Through a conversion, as every other reference an `await` reads:
        // the reader lends the promise's reference, and an external call's
        // result is counted as the caller's own, so the conversion is what
        // takes the reference the call's release gives back.
        let boxed = build.push(OpKind::Convert(lent), boxed_ty);
        let root = build.push(
            OpKind::FieldGet {
                object: boxed,
                field: 0,
            },
            HirType::NativePointer(root),
        );
        build.values[awaited.0 as usize].kind = OpKind::Convert(root);
        build.ops.push(awaited);
        if let Some(slot) = slot_of.get(&awaited).copied() {
            build.set(frame, slot, awaited);
        }
        return;
    }
    let Some(reader) = settled_reader(payload) else {
        unreachable!("a `void` payload returned above");
    };
    let value = build.push(
        OpKind::Call {
            callee: super::Callee::External(reader.to_owned()),
            args: vec![held],
            frame: None,
        },
        settled_storage(payload),
    );
    build.values[awaited.0 as usize].kind = if read_by_unerasing(payload) {
        OpKind::unerase(value)
    } else {
        OpKind::Convert(value)
    };
    build.ops.push(awaited);
    if let Some(slot) = slot_of.get(&awaited).copied() {
        build.set(frame, slot, awaited);
    }
}

/// A terminator with every spilled operand read back out of the frame.
///
/// The loads land in the block the terminator ends, so they are ordinary
/// operations that dominate their use the way any other does.
fn reload_terminator(
    build: &mut Build,
    frame: ValueId,
    slot_of: &rustc_hash::FxHashMap<ValueId, u32>,
    terminator: Terminator,
) -> Terminator {
    let mut loaded: rustc_hash::FxHashMap<ValueId, ValueId> = rustc_hash::FxHashMap::default();
    for operand in super::operands_of_terminator(&terminator) {
        if slot_of.contains_key(&operand) && !loaded.contains_key(&operand) {
            let value = reload(build, frame, slot_of, operand);
            loaded.insert(operand, value);
        }
    }
    let swap = |value: ValueId| loaded.get(&value).copied().unwrap_or(value);
    match terminator {
        Terminator::Return(value) => Terminator::Return(value.map(swap)),
        Terminator::Jump { target, args } => Terminator::Jump {
            target,
            args: args.into_iter().map(swap).collect(),
        },
        Terminator::Branch {
            cond,
            then_target,
            then_args,
            else_target,
            else_args,
        } => Terminator::Branch {
            cond: swap(cond),
            then_target,
            then_args: then_args.into_iter().map(swap).collect(),
            else_target,
            else_args: else_args.into_iter().map(swap).collect(),
        },
        Terminator::Unreachable => Terminator::Unreachable,
        Terminator::FellThrough => Terminator::FellThrough,
    }
}

/// A terminator with its targets moved to the segment each block begins at, and
/// its operands shifted.
fn retarget(
    terminator: &Terminator,
    starts: &[u32],
    shift: impl Fn(ValueId) -> ValueId,
) -> Terminator {
    let target = |block: super::BlockId| super::BlockId(starts[block.0 as usize]);
    match terminator {
        // The resume function returns nothing: what the original handed back is
        // in the frame, and there is nobody left to hand it to.
        Terminator::Return(_) => Terminator::Return(None),
        Terminator::Jump { target: to, args } => Terminator::Jump {
            target: target(*to),
            args: args.iter().map(|value| shift(*value)).collect(),
        },
        Terminator::Branch {
            cond,
            then_target,
            then_args,
            else_target,
            else_args,
        } => Terminator::Branch {
            cond: shift(*cond),
            then_target: target(*then_target),
            then_args: then_args.iter().map(|value| shift(*value)).collect(),
            else_target: target(*else_target),
            else_args: else_args.iter().map(|value| shift(*value)).collect(),
        },
        Terminator::Unreachable => Terminator::Unreachable,
        Terminator::FellThrough => Terminator::FellThrough,
    }
}

/// The blocks a resumption enters first: which state is this, and where does it
/// go?
///
/// A chain of comparisons, because the IR's only multi-way terminator is a
/// two-way branch. One test per state, then a block nothing reaches so the last
/// test has somewhere to send a state that cannot happen.
fn dispatch_chain(
    build: &mut Build,
    frame: ValueId,
    resume_at: &[super::BlockId],
    abrupt: &[(i64, usize)],
    mode: Mode,
) -> Vec<super::Block> {
    let state = build.get(
        frame,
        FIELD_STATE,
        HirType::Int {
            bits: 32,
            signed: true,
        },
    );
    // Each state's own test, then ways to enter a yield with a completion.
    let tests = resume_at
        .iter()
        .enumerate()
        .map(|(which, target)| (i64::try_from(which).unwrap_or(0), *target))
        .chain(
            abrupt
                .iter()
                .map(|&(marker, which)| (marker, resume_at[which])),
        );
    let mut blocks = Vec::new();
    for (which, (marker, target)) in tests.enumerate() {
        let marker = build.constant(marker);
        let same = build.push(
            OpKind::Binary {
                op: super::BinOp::Eq,
                lhs: state,
                rhs: marker,
            },
            HirType::Bool,
        );
        blocks.push(super::Block {
            params: Vec::new(),
            ops: std::mem::take(&mut build.ops),
            terminator: Terminator::Branch {
                cond: same,
                then_target: target,
                then_args: Vec::new(),
                else_target: super::BlockId(u32::try_from(which + 1).unwrap_or(0)),
                else_args: Vec::new(),
            },
        });
    }
    // Outside the markers: completed (-1), or closed at a `yield` that runs
    // nothing on the way out, which finishes here.
    // Async functions are resumed by a single pending reaction, whereas a
    // generator can be stepped any number of times after completion.
    let terminator = match mode {
        Mode::Async { .. } => Terminator::Unreachable,
        Mode::Generator => {
            let done = build.push(OpKind::ConstBool(true), HirType::Bool);
            Terminator::Return(Some(done))
        }
        Mode::AsyncGenerator { queued } => {
            // A step of a finished generator, which a walk may still take. A
            // request made by hand is answered before it gets here
            // (`lower::async_generators`' `#drain`).
            if !queued {
                settle_finished_step(build, frame, mode);
            }
            Terminator::Return(None)
        }
    };
    blocks.push(super::Block {
        params: Vec::new(),
        ops: std::mem::take(&mut build.ops),
        terminator,
    });
    blocks
}

#[cfg(test)]
mod resume_name_tests {
    use super::{resume_name, resumed_function};

    #[test]
    fn a_resumption_reads_back_as_the_function_it_resumes() {
        for function in ["g", "g@raises", "a__b", "R<str>#m", "a__resume_b"] {
            assert_eq!(
                resumed_function(&resume_name(function)),
                Some(function),
                "{function}"
            );
        }
        for name in ["g", "__resume", "g__resumed", "g__resume@raises"] {
            assert_eq!(resumed_function(name), None, "{name}");
        }
    }
}
