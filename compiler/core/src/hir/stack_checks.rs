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

use rustc_hash::{FxHashMap, FxHashSet};

use super::{
    Absent, BinOp, Block, BlockId, Callee, ClassIdentity, Func, HirType, Layout, ManagedType, Op,
    OpKind, Printed, Program, Terminator, TypeId, ValueId, backend::Backend, builtin,
    provided_error_symbol, provided_error_type, runtime::REGION_DETACH,
    runtime::STACK_CHECK_OR_EXIT, runtime::STACK_EXHAUSTED, zero_of,
};

const ERROR: &str = "RangeError";
const MESSAGE: &str = "Maximum call stack size exceeded";
const STRING: HirType = HirType::Managed(ManagedType::String);

pub(super) fn prepare(program: &mut Program, backend: Backend) {
    if backend == Backend::Jvm {
        return;
    }
    let cycles = Cycles::of(program);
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

/// The program's call graph, condensed: which calls of a body can come back
/// to it.
///
/// Every call has the set of bodies it can enter: a direct call its callee; a
/// closure call whose receiver can hold only one closure that closure's body,
/// the same resolution `devirtualize_closures` makes it direct by
/// ([`fields::resolved_closure_calls`](super::fields::resolved_closure_calls));
/// any other call through a slot (closure or virtual) every implementation the
/// class tables hold for that slot ([`Program::slot_targets`], the complete
/// list); a
/// C function every body C can call back, which is a closure's first method
/// through a bridge and the conversions a bridge runs; and a runtime call
/// handed an object every printer the runtime can enter. The runtime calls
/// program code in no other way on the stack it was called on: a timer's or a
/// reaction's callback runs from the event loop.
struct Cycles {
    names: FxHashMap<String, usize>,
    resolved: FxHashMap<(usize, usize), usize>,
    component: Vec<usize>,
    slots: FxHashMap<u32, Vec<usize>>,
    printers: Vec<usize>,
    bridged: Vec<usize>,
}

impl Cycles {
    fn of(program: &Program) -> Self {
        let names: FxHashMap<String, usize> = program
            .funcs
            .iter()
            .enumerate()
            .map(|(at, func)| (func.name.clone(), at))
            .collect();
        let printers: Vec<usize> = program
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
            .collect();
        let slots = program.slot_targets();
        let bridged: Vec<usize> = slots
            .get(&0)
            .into_iter()
            .flatten()
            .copied()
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
        let resolved = super::fields::resolved_closure_calls(program)
            .into_iter()
            .filter_map(|(call, name)| Some((call, *names.get(&name)?)))
            .collect();
        let mut cycles = Self {
            names,
            resolved,
            component: Vec::new(),
            slots,
            printers,
            bridged,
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
        match callee {
            Callee::Direct(name) => self.names.get(name).map_or(&[], std::slice::from_ref),
            Callee::Closure { slot } => self
                .resolved
                .get(&(at, value))
                .map_or_else(|| self.in_slot(*slot), std::slice::from_ref),
            Callee::Virtual { slot, .. } => self.in_slot(*slot),
            Callee::Native(_) => &self.bridged,
            Callee::External(_) if hands_an_object(func, args) => &self.printers,
            Callee::External(_) => &[],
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

fn range_error(program: &mut Program) -> ErrorLayout {
    let ty = provided_type(program, ERROR).unwrap_or_else(|| {
        let index = builtin::error_index(ERROR).expect("RangeError is a provided error class");
        let ty = provided_error_type(index);
        let base = provided_type(program, "Error");
        let name = if program.layouts.iter().any(|layout| layout.name == ERROR) {
            format!("{ERROR}{}", ty.0)
        } else {
            ERROR.to_owned()
        };
        program.layouts.push(Layout {
            types: vec![ty],
            interfaces: Vec::new(),
            fields: builtin::error_fields(ERROR),
            methods: Vec::new(),
            base,
            name,
        });
        program.classes.push(ClassIdentity {
            symbol: provided_error_symbol(index),
            name: ERROR.to_owned(),
            source: None,
            types: vec![ty],
        });
        ty
    });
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
