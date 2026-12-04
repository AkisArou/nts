//! Escaping outcomes are a column of the existing shared call index.
//! A return type or entry name never proves `NoRaise`. Only accepted placed
//! producers, their actual bodies and the helper contract can close an edge.

use std::collections::{BTreeMap, VecDeque};

use super::super::{Callee, EntryUnwind, HirType, Op, OpKind, Program, runtime};

/// A direct-call view of the outcomes that can skip an ownership handoff.
/// Indirect producers are unsealed, so no dispatch precision is assumed.
pub(in crate::hir) struct DirectEffects<'p> {
    by_name: BTreeMap<&'p str, usize>,
    skips_handoff: Vec<bool>,
    exit: Exit,
}

impl<'p> DirectEffects<'p> {
    pub(in crate::hir) fn of(program: &'p Program) -> Self {
        let by_name: BTreeMap<_, _> = program
            .funcs
            .iter()
            .enumerate()
            .map(|(at, func)| (func.name.as_str(), at))
            .collect();
        let edges = program
            .funcs
            .iter()
            .map(|func| {
                func.blocks
                    .iter()
                    .flat_map(|block| &block.ops)
                    .filter_map(|id| {
                        if let OpKind::Call {
                            callee: Callee::Direct(name),
                            ..
                        } = &func.value(*id).kind
                        {
                            by_name.get(name.as_str()).copied()
                        } else {
                            None
                        }
                    })
                    .collect()
            })
            .collect::<Vec<_>>();
        let exit = Exit::of(program);
        let (skips_handoff, _, _) = propagate(program, &edges, &by_name, exit, Query::Handoff);
        Self {
            by_name,
            skips_handoff,
            exit,
        }
    }

    pub(in crate::hir) fn may_skip_handoff(&self, op: &Op) -> bool {
        if let OpKind::Call {
            callee: Callee::Direct(name),
            ..
        } = &op.kind
        {
            return self
                .by_name
                .get(name.as_str())
                .is_none_or(|at| self.skips_handoff[*at]);
        }
        Query::Handoff.includes(intrinsic(op, &self.by_name, self.exit))
    }
}

/// What an uncaught exception does to the program, by its product contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::hir) enum Exit {
    /// The host can resume or its contract is missing. Keep the transfer.
    Unknown,
    /// Every entry is terminal: `nts_uncaught` ends the process, so no
    /// surviving caller observes its payload or anything live at the call,
    /// and nothing reenters through it (`regions::helper` reads it the same way).
    ///
    /// No program code runs after it: `nts_uncaught` (`runtime/c/nts_runtime.c`)
    /// jumps to a landing only where one is pushed, and only Node-API entries
    /// push one (a resuming product); otherwise it reads the payload's message,
    /// prints and calls `exit(1)`. The opt-in census `atexit` hook writes
    /// allocator counters without running program code. Native products dispatch
    /// neither process exit listeners nor uncaught exception listeners
    /// (`runtime/node/process/process.c` and `bindings.node.mjs`) and have no
    /// finalization callbacks. If the runtime starts running compiled code
    /// during uncaught exit, the product must keep the transfer.
    Terminates,
}

impl Exit {
    #[must_use]
    pub(in crate::hir) fn of(program: &Program) -> Self {
        if program.entry_unwind == Some(EntryUnwind::Terminal) {
            Self::Terminates
        } else {
            Self::Unknown
        }
    }

    pub(in crate::hir) fn terminates(self, kind: &OpKind) -> bool {
        self == Self::Terminates && is_uncaught(kind)
    }
}

pub(in crate::hir) fn is_uncaught(kind: &OpKind) -> bool {
    matches!(kind, OpKind::Call { callee: Callee::External(name), .. } if name == "nts_uncaught")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Continues,
    Escapes,
    Terminates,
}

#[derive(Clone, Copy)]
enum Query {
    Escape,
    Handoff,
}

impl Query {
    fn includes(self, outcome: Outcome) -> bool {
        match outcome {
            Outcome::Continues => false,
            Outcome::Escapes => true,
            // A terminal call skips the remaining work of the caller.
            Outcome::Terminates => matches!(self, Self::Handoff),
        }
    }
}

/// This operation's own outcome, excluding complete exceptional successors.
/// The call index propagates outcomes from direct body calls.
fn intrinsic(op: &Op, by_name: &BTreeMap<&str, usize>, exit: Exit) -> Outcome {
    if exit.terminates(&op.kind) {
        return Outcome::Terminates;
    }
    let escapes = match &op.kind {
        OpKind::Call {
            callee: Callee::Direct(name),
            ..
        } => !by_name.contains_key(name.as_str()),
        OpKind::Call {
            callee: Callee::External(name),
            ..
        } => runtime::has_exceptional_outcome(name),
        OpKind::Binary { .. } | OpKind::Unary { .. } => op.ty == HirType::BigInt,
        OpKind::Param(_)
        | OpKind::BlockParam(_)
        | OpKind::ConstInt(_)
        | OpKind::ConstFloat(_)
        | OpKind::ConstBool(_)
        | OpKind::ConstNull
        | OpKind::ConstUndefined
        | OpKind::ConstString(_)
        | OpKind::ConstTemplate { .. }
        | OpKind::ClosureStatic
        | OpKind::ObjectNew { .. }
        | OpKind::ArrayNew { .. }
        | OpKind::Erase { .. }
        | OpKind::Unerase { .. }
        | OpKind::Convert(_)
        | OpKind::FieldView { .. }
        | OpKind::NativeStringView { .. }
        | OpKind::OptionalPayload(_)
        | OpKind::Optional { .. }
        | OpKind::OptionalDefined(_)
        | OpKind::GlobalGet(_)
        | OpKind::GlobalSet { .. }
        | OpKind::FieldGet { .. }
        | OpKind::FieldSet { .. }
        | OpKind::ArrayGet { .. }
        | OpKind::ArraySet { .. }
        | OpKind::Length(_)
        | OpKind::StringUnitAt { .. }
        | OpKind::TagOf { .. }
        | OpKind::InstanceOf { .. }
        | OpKind::CellReady { .. }
        | OpKind::NativeMalloc { .. }
        | OpKind::Retain(_)
        | OpKind::Release(_) => false,
        // Includes suspension/reentry and future implicit producers. An
        // unrecognised producer never grants a proved-empty event set. A
        // dispatch slot alone does not seal incoming implementations.
        _ => true,
    };
    if escapes {
        Outcome::Escapes
    } else {
        Outcome::Continues
    }
}

pub(super) fn escaping(
    program: &Program,
    edges: &[Vec<usize>],
    by_name: &BTreeMap<&str, usize>,
    exit: Exit,
) -> (Vec<bool>, Vec<bool>, usize) {
    propagate(program, edges, by_name, exit, Query::Escape)
}

/// Each column promotes once and visits a caller edge at most twice across
/// the two columns. The caller supplies the edges of its existing call index.
fn propagate(
    program: &Program,
    edges: &[Vec<usize>],
    by_name: &BTreeMap<&str, usize>,
    exit: Exit,
    query: Query,
) -> (Vec<bool>, Vec<bool>, usize) {
    let mut work = edges.len();
    let mut callers = vec![Vec::new(); edges.len()];
    for (from, targets) in edges.iter().enumerate() {
        for &to in targets {
            callers[to].push(from);
            work += 1;
        }
    }
    let mut raises = vec![false; edges.len()];
    let mut reenters = vec![false; edges.len()];
    let mut pending = VecDeque::new();
    for (at, function) in program.funcs.iter().enumerate() {
        let mut unknown = function.abstract_declaration || function.blocks.is_empty();
        let mut reentry = unknown;
        for &id in function.blocks.iter().flat_map(|block| &block.ops) {
            work += 1;
            let op = function.values.get(id.0 as usize);
            let Some(op) = op else {
                unknown = true;
                reentry = true;
                continue;
            };
            let outcome = intrinsic(op, by_name, exit);
            unknown |= query.includes(outcome);
            reentry |= match &op.kind {
                OpKind::Call {
                    callee: Callee::Direct(name),
                    ..
                } => !by_name.contains_key(name.as_str()),
                OpKind::Call {
                    callee: Callee::External(name),
                    ..
                } => {
                    outcome != Outcome::Terminates
                        && (super::super::regions::helper(name, program.entry_unwind).is_none()
                            || runtime::has_exceptional_outcome(name))
                }
                OpKind::Call { .. }
                | OpKind::Await { .. }
                | OpKind::Suspend { .. }
                | OpKind::PromiseSubscribe { .. } => true,
                _ => Query::Escape.includes(outcome),
            };
        }
        raises[at] = unknown;
        reenters[at] = reentry;
        if unknown || reentry {
            pending.push_back(at);
        }
    }
    while let Some(child) = pending.pop_front() {
        for &parent in &callers[child] {
            work += 1;
            let changed =
                (raises[child] && !raises[parent]) || (reenters[child] && !reenters[parent]);
            raises[parent] |= raises[child];
            reenters[parent] |= reenters[child];
            if changed {
                pending.push_back(parent);
            }
        }
    }
    raises.truncate(program.funcs.len());
    reenters.truncate(program.funcs.len());
    (raises, reenters, work)
}

pub(super) fn unsealed(
    op: &Op,
    by_name: &BTreeMap<&str, usize>,
    raises: &[bool],
    exit: Exit,
) -> Option<String> {
    if let OpKind::Call {
        callee: Callee::Direct(name),
        ..
    } = &op.kind
    {
        return by_name
            .get(name.as_str())
            .is_none_or(|at| raises[*at])
            .then(|| format!("unsealed body outcome: {name}"));
    }
    Query::Escape
        .includes(intrinsic(op, by_name, exit))
        .then(|| match &op.kind {
            OpKind::Call { callee, .. } => format!("unsealed call outcome: {callee:?}"),
            _ => "unsealed producer outcome".to_owned(),
        })
}
