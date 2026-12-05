//! Materialize the native stack effect before ownership and backend lowering.
//!
//! For the native backends only, a body on a cycle of the program's calls
//! compares the stack pointer against its thread's limit **before a call that
//! can close the cycle**, and throws JavaScript's `RangeError` when it is past
//! it. The cycles are this program's, read here where every body is a
//! function and every slot has its table: lowering's symbol graph has no node
//! for an unnamed closure, nor an edge for a callback a builtin it inlined
//! calls.
//!
//! **Where the throw goes** is what lowering already made of the body. A
//! raise from the call has a test after it (`raising_calls`), whose `took`
//! block is the handler's or the caller's; an `async` body rejects; a body
//! lowering made a raiser (every named body on a cycle of its graph, and
//! every caller of something it cannot resolve) returns it. Any other body is
//! one lowering found no handler to raise to: what calls it inside a `try`
//! calls a raising copy instead (`raising_copies`), so the throw is uncaught.
//!
//! **Before the call, not at entry.** A check reads the stack pointer, and
//! LLVM's shrink-wrapping treats any read of it as a use of the frame: a check
//! at entry pins the prologue there, so a recursion's frameless leaf path
//! (`fib`'s `n < 2`) pays a push, a pop and a frame adjustment it never needed.
//! A call needs the frame anyway. A throw before the call is the throw node
//! makes at the callee's entry, since nothing of the callee has run: the same
//! handlers see it.
//!
//! **Which calls.** Every cycle of the running program's calls must pass a
//! checked call. A call is checked when a body it can enter ([`Cycles`]) is in
//! the caller's strongly connected component, so a call through a value is
//! checked only where some closure or method its slot holds can come back. A
//! frame's stack pointer does not move between its calls, so one check on
//! every path to a call covers all calls after it (a must-analysis over the
//! blocks).
//!
//! **Margin.** The limit leaves a fixed headroom above the thread's stack end
//! (`nts_stack_exhausted`): what runs below the last passed check is one
//! callee's frame, the acyclic chain of bodies that never check, and the
//! runtime helpers they call, plus the throw's own path. All of those are
//! bounded by the program's text, not by its input; the headroom is sized for
//! them, and a stack that still runs out stops at the guard page as before.

use nts_semantic_schema::{GeneratedReason, Origin};
use rustc_hash::{FxHashMap, FxHashSet};

use super::{
    Absent, BinOp, Block, BlockId, Callee, Func, HirType, ManagedType, Op, OpKind, Printed,
    Program, Terminator, TypeId, ValueId, backend::Backend, builtin, provided_error_symbol,
    runtime::REGION_DETACH, runtime::STACK_CHECK_OR_EXIT, runtime::STACK_EXHAUSTED, zero_of,
};

const ERROR: &str = builtin::STACK_OVERFLOW_ERROR;
const MESSAGE: &str = "Maximum call stack size exceeded";
const STRING: HirType = HirType::Managed(ManagedType::String);

pub(super) fn prepare(program: &mut Program, backend: Backend) {
    let holds = program.can_overflow == Some(false);
    if backend == Backend::Jvm && !holds {
        return;
    }
    let cycles = Cycles::of(program, Edges::Prepared);
    // On every backend, so the JVM's preparations hold lowering's answer too.
    if holds {
        hold_to_lowering(program, &cycles);
    }
    if backend == Backend::Jvm {
        return;
    }
    let terminal = program.entry_unwind == Some(super::EntryUnwind::Terminal);
    let plans: Vec<(usize, Vec<Site>)> = program
        .funcs
        .iter()
        .enumerate()
        .map(|(at, func)| (at, sites(func, at, &cycles, terminal)))
        .filter(|(_, sites)| !sites.is_empty())
        .collect();
    // The error is made only where something can receive it.
    let error = plans
        .iter()
        .flat_map(|(_, sites)| sites)
        .any(|site| !matches!(site.route, Route::Exit))
        .then(|| range_error(program));
    for (at, sites) in plans {
        for site in sites {
            split(&mut program.funcs[at], &site, error.as_ref());
        }
    }
}

/// One check: before the op at `position` of `block`, and where its throw goes.
struct Site {
    block: BlockId,
    position: usize,
    route: Route,
}

#[derive(Clone, Copy)]
enum Route {
    /// To the `took` block of the call's own `nts_raising` test, which takes
    /// the raise to this body's handler or returns it to the caller. See
    /// `lower::raising_calls::test_for_a_raise` for the shape.
    Took(BlockId),
    /// The body rejects its promise.
    Rejects(ValueId),
    /// The body returns it to its caller, which tests for it.
    Returns,
    /// Nothing catches it, and the product delivers an uncaught throw to a
    /// surviving host landing (`EntryUnwind::Resuming`), which needs it made.
    Uncaught,
    /// Nothing catches it, and the process ends: the runtime prints node's
    /// uncaught `RangeError`, so no error is made, and the check is the one
    /// call `nts_stack_check_or_exit`, which ends the process past the limit.
    Exit,
}

/// Whether some call of the lowered `program` can close a cycle, on any
/// native backend: the question lowering asks before it lays out the
/// `RangeError` a check throws (`lower::provided_errors`).
///
/// **A superset of what [`prepare`] finds.** Lowering decides every class's
/// printer, tests and identity from its layouts, so the class must exist
/// before preparation places any check. The edges here are the prepared ones
/// or wider ([`Edges::Lowered`]), and what preparation does to calls --
/// resolve a closure call, inline, copy a body to raise, write an entry or an
/// adapter, prune -- turns each of its edges into a path of these, so every
/// cycle it can see is one here. [`hold_to_lowering`] stops on one that is
/// not. A program with no such cycle carries no `RangeError` it never throws.
///
/// `printers` names every implementation a runtime call can enter to print
/// an object: each class's own `toString` an implicit conversion can reach,
/// in both its plain and raising entries (`lower::printed::edges::Plan`).
pub(super) fn can_overflow(program: &Program, printers: &[String]) -> bool {
    let cycles = Cycles::of(program, Edges::Lowered { printers });
    program.funcs.iter().enumerate().any(|(at, func)| {
        (0..func.values.len()).any(|value| {
            cycles
                .targets(func, at, value)
                .iter()
                .any(|&callee| cycles.component[callee] == cycles.component[at])
        })
    })
}

/// Stop on a cycle of the prepared program that the lowered program, read by
/// [`can_overflow`], did not have: lowering then laid out no `RangeError`, and
/// a check here would throw a class the program's printers, tests and
/// identities never covered. A compiler defect, never a refusal of the
/// program: the edges lowering reads must widen to whatever call names it.
fn hold_to_lowering(program: &Program, cycles: &Cycles) {
    for (at, func) in program.funcs.iter().enumerate() {
        for (value, op) in func.values.iter().enumerate() {
            let closes = cycles
                .targets(func, at, value)
                .iter()
                .any(|&callee| cycles.component[callee] == cycles.component[at]);
            if closes {
                let OpKind::Call { callee, .. } = &op.kind else {
                    unreachable!("only a call has targets");
                };
                panic!(
                    "compiler defect: `{}` makes {} that closes a cycle of the prepared program, \
                     where lowering's widened call graph (`stack_checks::can_overflow`) had none, \
                     so no `RangeError` is laid out for its stack check to throw",
                    func.name,
                    edge_kind(callee, cycles.called.contains_key(&(at, value))),
                );
            }
        }
    }
}

/// The kind of edge a call is, as [`Cycles::targets`] reads it.
fn edge_kind(callee: &Callee, resolved: bool) -> String {
    match callee {
        Callee::Direct(name) => format!("a direct call of `{name}`"),
        Callee::Closure { slot } if resolved => {
            format!("a closure call through slot {slot}, whose receiver holds one closure class")
        }
        Callee::Closure { slot } => format!("a closure call through slot {slot}"),
        Callee::Virtual { slot, .. } => format!("a virtual call through slot {slot}"),
        Callee::Native(_) => "a call of a C function, which can call back".to_owned(),
        Callee::External(name) => format!("a runtime call of `{name}` handed an object"),
    }
}

/// Which edges a [`Cycles`] holds.
#[derive(Clone, Copy)]
enum Edges<'a> {
    /// The prepared program's, where every check is placed.
    Prepared,
    /// The lowered program's, widened to what the rest of lowering and
    /// preparation can make of it: a call through a slot enters every body
    /// that takes its kind of receiver ([`Receivers`]), and a runtime call
    /// handed an object every class's own `toString` (`printers`), since the
    /// tables and how each layout prints are completed after lowering lays out
    /// its classes.
    Lowered { printers: &'a [String] },
}

/// The program's call graph, condensed: which calls of a body can come back
/// to it.
///
/// Every call has the set of bodies it can enter, by kind:
/// - **a direct call** its callee. This is also how lowering writes the
///   implicit calls the language makes on a known receiver: a getter or a
///   setter, a constructor and the `super` call in it (with the field
///   initializers it runs), the resume of a generator a `for-of` drives, a
///   class's own `toString` in a template literal or a `+` with a string,
///   and the functions `JSON.stringify` of a class is lowered to. A callback
///   a builtin runs (`map`, `forEach`, a `sort` comparator) is lowered into
///   the caller's loop, as a direct or a closure call.
/// - **a closure call** whose receiver can hold only one closure class that
///   class's bodies, the receiver analysis `devirtualize_closures` makes it
///   direct by
///   ([`fields::called_closure_classes`](super::fields::called_closure_classes)),
///   and any other every implementation its slot holds; [`Edges::Lowered`]
///   reads that as every closure's body ([`Receivers`]).
/// - **a virtual call** every implementation the class tables hold for its
///   slot ([`Program::slot_targets`], the complete list): an overridden
///   method, and `next` on an `Iterator` a `for-of` drives. [`Edges::Lowered`]
///   reads it as every body with an object receiver.
/// - **a C function** every body C can call back: every closure's `call`,
///   which a bridge runs, and the conversions a bridge runs. Read from each
///   closure's layout, not from the first slot, which is the closure slot only
///   in a program with no override. [`Edges::Lowered`] reads every closure's
///   body.
/// - **a runtime call handed an object** every printer the runtime can enter
///   (`nts_value_to_string` and the other conversions of a value whose class
///   is not known). The runtime calls program code in no other way on the
///   stack it was called on: a timer's or a promise reaction's callback runs
///   from the event loop, on a stack that has unwound, as node runs it.
///
/// Implicit calls lowering does not make, so no edge is owed for them:
/// `valueOf` and `Symbol.toPrimitive` (a conversion of an object to a number
/// is refused), a spread of anything but an array (refused), and an accessor
/// `JSON.stringify` would read (it reads own fields; a class's accessors are
/// on its prototype, which node does not read either).
struct Cycles {
    names: FxHashMap<String, usize>,
    /// The one closure class a closure call's receiver can hold.
    called: FxHashMap<(usize, usize), TypeId>,
    /// Each closure class's bodies: every function taking it as its receiver.
    bodies: FxHashMap<TypeId, Vec<usize>>,
    component: Vec<usize>,
    slots: FxHashMap<u32, Vec<usize>>,
    printers: Vec<usize>,
    bridged: Vec<usize>,
    /// [`Edges::Lowered`]'s reading of a call through a slot.
    receivers: Option<Receivers>,
}

/// The bodies a call through a slot can enter, read without the slots.
///
/// Lowering's tables are not complete when it asks [`can_overflow`]: the
/// uniform entries every closure call dispatches through, the raising slots
/// and the interface adapters are written after its classes are laid out. Each
/// of those forwards to a body that already exists and takes the receiver the
/// table dispatches on. So a closure call its receiver does not resolve enters
/// every body whose receiver is a closure, and a virtual call every body whose
/// receiver is any other object -- including the raising copies of both.
struct Receivers {
    closures: Vec<usize>,
    objects: Vec<usize>,
}

impl Receivers {
    fn of(program: &Program) -> Self {
        let mut receivers = Self {
            closures: Vec::new(),
            objects: Vec::new(),
        };
        for (at, func) in program.funcs.iter().enumerate() {
            if let Some(HirType::Managed(ManagedType::Object(ty))) =
                func.params.first().map(|param| &param.ty)
            {
                if super::is_closure_type(*ty) {
                    receivers.closures.push(at);
                } else {
                    receivers.objects.push(at);
                }
            }
        }
        receivers
    }
}

impl Cycles {
    fn of(program: &Program, edges: Edges<'_>) -> Self {
        let names: FxHashMap<String, usize> = program
            .funcs
            .iter()
            .enumerate()
            .map(|(at, func)| (func.name.clone(), at))
            .collect();
        let slots = program.slot_targets();
        let printers: Vec<usize> = if let Edges::Lowered { printers } = edges {
            printers
                .iter()
                .filter_map(|name| names.get(name).copied())
                .collect::<FxHashSet<_>>()
                .into_iter()
                .collect()
        } else {
            program
                .printed
                .values()
                .chain(
                    program
                        .printed_classes
                        .values()
                        .flat_map(|classes| classes.values()),
                )
                .filter_map(|printed| match printed {
                    Printed::By(name) => names.get(name).copied(),
                    _ => None,
                })
                .collect::<FxHashSet<_>>()
                .into_iter()
                .collect()
        };
        let mut bodies: FxHashMap<TypeId, Vec<usize>> = FxHashMap::default();
        for (at, func) in program.funcs.iter().enumerate() {
            if let Some(HirType::Managed(ManagedType::Object(ty))) =
                func.params.first().map(|param| &param.ty)
                && super::is_closure_type(*ty)
            {
                bodies.entry(*ty).or_default().push(at);
            }
        }
        let receivers = matches!(edges, Edges::Lowered { .. }).then(|| Receivers::of(program));
        // A bridge runs a closure's `call` (`Layout::closure_call`), which
        // lowering's reading widens to every closure's body.
        let bridged: Vec<usize> = match &receivers {
            Some(receivers) => receivers.closures.clone(),
            None => program
                .layouts
                .iter()
                .filter(|layout| layout.types.iter().copied().any(super::is_closure_type))
                .filter_map(|layout| names.get(layout.closure_call()?).copied())
                .collect(),
        }
        .into_iter()
        .chain(program.funcs.iter().flat_map(|func| {
            func.values.iter().flat_map(|op| match &op.kind {
                OpKind::NativeBridge { bridging, .. } => bridging
                    .converted
                    .iter()
                    .filter_map(|converted| names.get(&converted.function).copied())
                    .collect(),
                _ => Vec::new(),
            })
        }))
        .collect::<FxHashSet<_>>()
        .into_iter()
        .collect();
        let mut cycles = Self {
            names,
            called: super::fields::called_closure_classes(program),
            bodies,
            component: Vec::new(),
            slots,
            printers,
            bridged,
            receivers,
        };
        let edges: Vec<Vec<usize>> = program
            .funcs
            .iter()
            .enumerate()
            .map(|(at, func)| {
                (0..func.values.len())
                    .flat_map(|value| cycles.targets(func, at, value))
                    .copied()
                    .collect()
            })
            .collect();
        cycles.component = super::strongly_connected(&edges);
        cycles
    }

    /// The bodies the call at value `value` of the body at `at` can enter
    /// before it returns.
    fn targets<'a>(&'a self, func: &Func, at: usize, value: usize) -> &'a [usize] {
        let OpKind::Call { callee, args, .. } = &func.values[value].kind else {
            return &[];
        };
        match (callee, &self.receivers) {
            (Callee::Direct(name), _) => self.names.get(name).map_or(&[], std::slice::from_ref),
            (Callee::Closure { slot }, receivers) => match self.called.get(&(at, value)) {
                Some(class) => self.bodies.get(class).map_or(&[], Vec::as_slice),
                None => receivers
                    .as_ref()
                    .map_or_else(|| self.in_slot(*slot), |receivers| &receivers.closures),
            },
            (Callee::Virtual { .. }, Some(receivers)) => &receivers.objects,
            (Callee::Virtual { slot, .. }, None) => self.in_slot(*slot),
            (Callee::Native(_), _) => &self.bridged,
            (Callee::External(_), _) if hands_an_object(func, args) => &self.printers,
            (Callee::External(_), _) => &[],
        }
    }

    fn in_slot(&self, slot: u32) -> &[usize] {
        self.slots.get(&slot).map_or(&[], Vec::as_slice)
    }

    /// Whether this call of the body at `at` can close a cycle back to it,
    /// and so must be checked before it runs.
    fn closes(&self, func: &Func, at: usize, value: ValueId) -> bool {
        self.targets(func, at, value.0 as usize)
            .iter()
            .any(|&callee| self.component[callee] == self.component[at])
    }
}

/// Whether a runtime call is given something that may be an object, which it
/// may print by running the program's code.
fn hands_an_object(func: &Func, args: &[ValueId]) -> bool {
    args.iter().any(|arg| {
        matches!(
            func.values[arg.0 as usize].ty,
            HirType::Managed(ManagedType::Object(_) | ManagedType::Array(_))
                | HirType::Erased
                | HirType::PossiblyUndefined(_)
        )
    })
}

struct ErrorLayout {
    ty: TypeId,
    fields: Vec<(u32, &'static str)>,
}

fn provided_type(program: &Program, name: &str) -> Option<TypeId> {
    let symbol = provided_error_symbol(builtin::error_index(name)?);
    program.classes.iter().find_map(|class| {
        (class.symbol == symbol)
            .then(|| class.types.first().copied())
            .flatten()
    })
}

/// The `RangeError` lowering lays out where [`can_overflow`] answers yes
/// (`lower::provided_errors::lay_out_stack_overflow_error`), with what it
/// decides of every class: how it prints, which tests it passes. Asked only
/// where a check's throw is received, which [`hold_to_lowering`] has held to
/// that answer.
fn range_error(program: &Program) -> ErrorLayout {
    let ty = provided_type(program, ERROR).expect("lowering lays out the stack overflow's error");
    let layout = program.layout(ty).expect("the provided error's layout");
    let fields = [("message", MESSAGE), ("name", ERROR)]
        .into_iter()
        .filter_map(|(name, value)| Some((layout.index_of(name)?, value)))
        .collect();
    ErrorLayout { ty, fields }
}

/// A check before the first cycle-closing call of every block no check
/// dominates, and where each throws.
fn sites(func: &Func, at: usize, cycles: &Cycles, terminal: bool) -> Vec<Site> {
    let sites: Vec<Option<usize>> = func
        .blocks
        .iter()
        .map(|block| {
            block
                .ops
                .iter()
                .position(|&value| cycles.closes(func, at, value))
        })
        .collect();
    unchecked_sites(func, &sites)
        .into_iter()
        .map(|(block, position)| {
            let at = &func.blocks[block as usize];
            let route = if let Some(took) = raise_test(func, &at.ops[position..], &at.terminator) {
                Route::Took(took)
            } else if let Some(promise) = func.async_result {
                Route::Rejects(promise)
            } else if func.raises {
                Route::Returns
            } else if terminal {
                Route::Exit
            } else {
                Route::Uncaught
            };
            Site {
                block: BlockId(block),
                position,
                route,
            }
        })
        .collect()
}

/// The blocks whose first site no check on every path reaches, with that
/// site's position. A forward must-analysis: a block is checked on entry when
/// every predecessor leaves checked, and leaves checked when it holds a site.
fn unchecked_sites(func: &Func, sites: &[Option<usize>]) -> Vec<(u32, usize)> {
    let count = func.blocks.len();
    let mut predecessors = vec![Vec::new(); count];
    for (from, block) in func.blocks.iter().enumerate() {
        for to in block.terminator.successors() {
            predecessors[to.0 as usize].push(from);
        }
    }
    // Optimistic start, so a loop's back edge does not refute its header.
    let mut leaves = vec![true; count];
    let entered = |leaves: &[bool], block: usize| {
        block != 0 && predecessors[block].iter().all(|&from| leaves[from])
    };
    let mut changed = true;
    while changed {
        changed = false;
        for block in 0..count {
            let out = entered(&leaves, block) || sites[block].is_some();
            if out != leaves[block] {
                leaves[block] = out;
                changed = true;
            }
        }
    }
    (0..count)
        .filter_map(|block| {
            let position = sites[block]?;
            (!entered(&leaves, block)).then(|| (u32::try_from(block).unwrap_or(u32::MAX), position))
        })
        .collect()
}

/// `block` becomes its ops before `position`, the check, and a branch to the
/// rest (a new block) or to the throw (another).
///
/// Where the process ends, the check is one call that returns while the stack
/// has room: a block ending the process would leave the frame no restore point
/// for LLVM's shrink-wrapping, and the prologue would move onto the frameless
/// base case.
fn split(func: &mut Func, site: &Site, error: Option<&ErrorLayout>) {
    let block = site.block;
    let Some(error) = error.filter(|_| !matches!(site.route, Route::Exit)) else {
        let mut checked = Vec::new();
        append(
            func,
            &mut checked,
            call(STACK_CHECK_OR_EXIT, vec![]),
            HirType::Void,
        );
        let ops = &mut func.blocks[block.0 as usize].ops;
        ops.splice(site.position..site.position, checked);
        return;
    };
    let rest = BlockId(u32::try_from(func.blocks.len()).unwrap_or(u32::MAX));
    let cold = BlockId(rest.0 + 1);
    let original = &mut func.blocks[block.0 as usize];
    let tail = original.ops.split_off(site.position);
    let terminator = std::mem::replace(&mut original.terminator, Terminator::Unreachable);
    let mut head = std::mem::take(&mut func.blocks[block.0 as usize].ops);
    let check = append(
        func,
        &mut head,
        call(STACK_EXHAUSTED, vec![]),
        HirType::Bool,
    );
    func.values[check.0 as usize].origin =
        Origin::generated(func.origin.location, GeneratedReason::StackGuard);
    func.blocks[block.0 as usize].ops = head;
    func.blocks[block.0 as usize].terminator = Terminator::Branch {
        cond: check,
        then_target: cold,
        then_args: Vec::new(),
        else_target: rest,
        else_args: Vec::new(),
    };
    func.blocks.push(Block {
        params: Vec::new(),
        ops: tail,
        terminator,
    });
    let failure = overflow(func, error, site.route);
    func.blocks.push(failure);
}

/// A stack guard splits a block without suspending its native storage. Its
/// success block is the remainder of the original block, provided it still
/// has only this entering edge and the guard ends the predecessor directly.
/// Read the generated fact on the operation so copies and renumbering carry
/// it with the check. A later CFG rewrite can invalidate the shape.
pub(super) fn continuations(func: &Func) -> Vec<Option<usize>> {
    let mut incoming = vec![0_usize; func.blocks.len()];
    for block in &func.blocks {
        for successor in block.terminator.successors() {
            incoming[successor.0 as usize] += 1;
        }
    }
    func.blocks
        .iter()
        .map(|block| {
            let Terminator::Branch {
                cond,
                then_args,
                else_target,
                else_args,
                ..
            } = &block.terminator
            else {
                return None;
            };
            let next = else_target.0 as usize;
            let guard = func.value(*cond);
            (next != 0
                && incoming[next] == 1
                && then_args.is_empty()
                && else_args.is_empty()
                && block.ops.last() == Some(cond)
                && guard.origin.generated == Some(GeneratedReason::StackGuard)
                && matches!(&guard.kind, OpKind::Call {
                    callee: Callee::External(name), args, frame: None,
                } if name == STACK_EXHAUSTED && args.is_empty()))
            .then_some(next)
        })
        .collect()
}

/// Where a raise from the call at the head of `tail` goes, when lowering
/// tested it: the `took` block of its `nts_raising` test, which takes the
/// raise to this body's handler or returns it to the caller. See
/// `lower::raising_calls::test_for_a_raise` for the shape.
fn raise_test(func: &Func, tail: &[ValueId], terminator: &Terminator) -> Option<BlockId> {
    let flag = *tail.get(1)?;
    let is_test = matches!(
        &func.values[flag.0 as usize].kind,
        OpKind::Call { callee: Callee::External(name), .. } if name == "nts_raising"
    );
    let Terminator::Branch {
        cond,
        then_target,
        then_args,
        ..
    } = terminator
    else {
        return None;
    };
    let tests_the_flag = matches!(
        &func.values[cond.0 as usize].kind,
        OpKind::Binary { op: BinOp::Ne, lhs, .. } if *lhs == flag
    );
    (is_test && tests_the_flag && then_args.is_empty()).then_some(*then_target)
}

fn overflow(func: &mut Func, error: &ErrorLayout, route: Route) -> Block {
    let mut ops = Vec::new();
    let object = append(
        func,
        &mut ops,
        OpKind::ObjectNew { frame: false },
        HirType::Managed(ManagedType::Object(error.ty)),
    );
    for &(field, text) in &error.fields {
        let value = append(func, &mut ops, OpKind::ConstString(text.into()), STRING);
        append(
            func,
            &mut ops,
            OpKind::FieldSet {
                object,
                field,
                value,
            },
            HirType::Void,
        );
    }
    // Inside a call region the object was bumped out of the region, which the
    // throw outlives; the runtime hands back a heap copy then.
    let detached = append(
        func,
        &mut ops,
        call(REGION_DETACH, vec![object]),
        HirType::Managed(ManagedType::Object(error.ty)),
    );
    let value = append(
        func,
        &mut ops,
        OpKind::Erase {
            value: detached,
            absent: Absent::Impossible,
            slots: Absent::Impossible,
        },
        HirType::Erased,
    );
    let terminator = match route {
        Route::Took(took) => {
            append(
                func,
                &mut ops,
                call("nts_raise", vec![value]),
                HirType::Void,
            );
            Terminator::Jump {
                target: took,
                args: Vec::new(),
            }
        }
        Route::Rejects(promise) => {
            append(
                func,
                &mut ops,
                call("nts_promise_reject_value", vec![promise, value]),
                HirType::Void,
            );
            Terminator::Return(Some(promise))
        }
        Route::Returns => {
            append(
                func,
                &mut ops,
                call("nts_raise", vec![value]),
                HirType::Void,
            );
            let ty = func.return_type.clone();
            let answer = (!matches!(ty, HirType::Void | HirType::Never))
                .then(|| append(func, &mut ops, zero_of(&ty), ty));
            Terminator::Return(answer)
        }
        Route::Uncaught | Route::Exit => {
            let detail = append(func, &mut ops, OpKind::ConstNull, STRING);
            append(
                func,
                &mut ops,
                call("nts_uncaught", vec![value, detail]),
                HirType::Void,
            );
            Terminator::Unreachable
        }
    };
    Block {
        params: Vec::new(),
        ops,
        terminator,
    }
}

fn call(name: &str, args: Vec<ValueId>) -> OpKind {
    OpKind::Call {
        callee: Callee::External(name.to_owned()),
        args,
        frame: None,
    }
}

fn append(func: &mut Func, ops: &mut Vec<ValueId>, kind: OpKind, ty: HirType) -> ValueId {
    let value = ValueId(u32::try_from(func.values.len()).unwrap_or(u32::MAX));
    func.values.push(Op {
        kind,
        ty,
        origin: func.origin.clone(),
    });
    ops.push(value);
    value
}
