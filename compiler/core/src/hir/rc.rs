//! Reference counting: where a reference is claimed and given up.
//!
//! # The convention, in one sentence
//!
//! Every managed value is owned by the function that names it, and every
//! consumption takes its own reference.
//!
//! That makes the rules local, which is the only way to get this right:
//!
//! - A value whose producer already returns a reference — an allocation, a
//!   concatenation, a call — starts owned.
//! - A value read out of somewhere that outlives the read — a field, an element
//!   — is retained at its definition, so it is owned like any other.
//! - A *parameter* is the exception: it is borrowed, never retained on entry and
//!   never released on exit. See below.
//! - Every consumption retains: storing into a field, passing on an edge,
//!   returning. The consumer's reference is its own.
//! - Every value is released where its live range ends.
//!
//! Retains and releases therefore pair up locally, and a mistake in one place
//! cannot be balanced by a mistake in another. Many of the pairs cancel; that is
//! what an optimizer is for, and a first implementation has to be correct
//! before it is clever.
//!
//! # Releases go on edges, not at the end of blocks
//!
//! A value can be live along one arm of a branch and dead along the other, and
//! "where the live range ends" is then not a block — it is an edge. Releasing at
//! the end of the branching block would free something the other arm reads;
//! releasing at the start of the successor would release twice when that
//! successor has another predecessor where the value is live.
//!
//! So an edge that has releases to place gets a block of its own, holding them
//! and a jump onward. That is the standard critical-edge split, and it is what
//! makes the placement exact rather than conservative — no path leaks and no
//! path releases twice.
//!
//! A terminator with no successors is the simple case: the function is leaving,
//! so everything it still holds is released. The returned value was retained for
//! the return, so what the caller receives survives it.
//!
//! # Inside a block, a release follows the last use
//!
//! A value that dies in a block -- defined or arriving there, and dead on
//! every edge out -- is released right after the last operation that reads
//! it, not at the block's end. In straight-line code the block is the whole
//! function, and "the block's end" held every temporary to the `return`: each
//! element an array read handed out, every string a loop body built.
//!
//! "Reads it" is wider than an operand. A borrowed load out of the value, an
//! erased or converted view of it, a raw pointer into its storage: each holds
//! no count, and each is only valid while the value is. So the last use is the
//! last operation reading the value *or anything leaning on it*, followed
//! through every value that holds no count of its own (`leans_on`). Where
//! something leaning on it is still live when the block ends, or the
//! terminator reads it, the release stays where it was.
//!
//! A counted *foreign* object is the exception, and keeps the block's end.
//! A platform may hold one without a count -- a delegate is an `assign`
//! property, a target is weak -- so its last use in the program is not its
//! last use. `parser.delegate = delegate; parser.parse()` released the
//! delegate before the parser sent to it. Objective-C's own locals behave
//! this way in practice, and Swift's last-use lifetimes are the hazard
//! `withExtendedLifetime` exists for.
//!
//! Two things that could run between a last use and the block's end cannot:
//! a `throw` ends its block (a call and `Unreachable`, or a jump to the
//! handler), and an `await` has already been split into blocks by
//! `suspend::transform`, which runs before this pass, so a value crossing it
//! is a frame field with a count of its own.
//!
//! # Parameters are borrowed
//!
//! A callee could retain each managed parameter on entry and release it on exit,
//! which is uniform and costs two atomic operations per argument per call. It is
//! also unnecessary, because the caller is already holding one.
//!
//! The argument is a value the caller owns — that is the invariant this module
//! maintains for every value — and the caller's release for it is placed either
//! at the end of the block containing the call or on an edge leaving that block.
//! Both are strictly after the call returns, and the call is synchronous. So the
//! object cannot reach zero while the callee is running, and the callee needs no
//! reference of its own.
//!
//! What the callee does with the parameter is unaffected. Storing it into a
//! field retains, returning it retains, passing it along an edge retains — the
//! rules above are about consumption, and they do not change. Only the entry
//! retain and the exit release go away, and with them the whole convention of a
//! function taking a reference just to give it back.
//!
//! This is the one place where correctness rests on an argument about the caller
//! rather than on a local rule, which is why it is spelled out rather than
//! assumed.
//!
//! # Handing a reference on is a move, not a copy
//!
//! A value that is passed on *and* dies where it is passed on does not need a
//! retain and a release: it needs neither. The consumer takes the reference this
//! function was already holding. `return new C()` is the everyday case — retain
//! for the caller, release because the local is dying, both on the same value
//! with nothing in between.
//!
//! Cancelling the pair is safe here for a reason worth stating, because it is
//! not safe in general. Suppose the same edge also releases an object `o` that
//! holds the moved value in a field, and that releasing `o` drops what its
//! fields hold. Without the retain, could the move leave the value at zero
//! before the consumer sees it? No — the store into `o`'s field took its own
//! reference, so the value is held twice and the local's reference is genuinely
//! the local's to give. That is the convention at the top of this module doing
//! the work it exists to do.
//!
//! A value stored *before* its last read is passed on too, and then the reads
//! that are left lean on the slot. That move is made only where the slot keeps
//! the value for them ([`MovedSlots`]).

pub(in crate::hir) mod last_use;

use super::liveness;
use super::memory::outcomes::Exit;
use super::own::moved_slots::MovedSlots;
use super::own::taken_slots::Quiet;
use super::own::{self, Ownership};
use super::{ArrayFill, BlockId, Func, HirType, Layout, ManagedType, Op, OpKind, Program, ValueId};

/// What one pass inserted.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Report {
    pub retains: usize,
    pub releases: usize,
    /// Hand-offs that needed neither, because the consumer took the reference
    /// the function was already holding.
    pub moves: usize,
    /// Loads that needed neither, because the slot they read stayed put.
    pub borrows: usize,
    /// Blocks whose store-move search exhausted its work budget.
    pub move_budget_exhaustions: usize,
}

pub fn insert(program: &mut Program) -> Result<Report, nts_diagnostics::Diagnostic> {
    let summaries = own::summarize(program, &program.layouts);
    insert_summarized(program, &summaries)
}

pub(super) fn insert_summarized(
    program: &mut Program,
    summaries: &own::Summaries,
) -> Result<Report, nts_diagnostics::Diagnostic> {
    let mut report = Report::default();
    let pairs = super::closed_pairs::Inputs::of(program);
    let layouts = program.layouts.clone();
    // The *declared* type of each global, which is not the type of whatever is
    // stored into it -- see `load_slot`.
    let globals: Vec<HirType> = program.globals.iter().map(|held| held.ty.clone()).collect();
    let mut quiet = Quiet::default();
    for at in callees_first(program) {
        let func = &mut program.funcs[at];
        // A region's clone counts nothing: what it makes is the region's,
        // immortal, and everything else it only reads (`regions`).
        if super::regions::is_clone(&func.name) {
            continue;
        }
        // Nothing an inert function does can invalidate a borrow, so nothing in
        // it needs a count -- except what leaves. See `own::inert`.
        let one = if own::inert(func) {
            count_only_returns(func, &layouts, summaries)
        } else {
            insert_into(
                func,
                Declared {
                    layouts: &layouts,
                    globals: &globals,
                },
                summaries,
                &quiet,
            )
            .map_err(|failure| failure.diagnostic(func))?
        };
        quiet.record(func, summaries.exit);
        report.retains += one.retains;
        report.releases += one.releases;
        report.moves += one.moves;
        report.borrows += one.borrows;
        report.move_budget_exhaustions += one.move_budget_exhaustions;
    }
    program.closed_pairs = pairs
        .map(super::closed_pairs::Inputs::finish)
        .unwrap_or_default();
    Ok(report)
}

/// The functions in an order that counts a callee before its callers, where no
/// cycle of calls prevents it: whether a call can start a collection is read
/// off the callee's own counts ([`Quiet`]).
fn callees_first(program: &Program) -> Vec<usize> {
    let index: rustc_hash::FxHashMap<&str, usize> = program
        .funcs
        .iter()
        .enumerate()
        .map(|(at, func)| (func.name.as_str(), at))
        .collect();
    let calls: Vec<Vec<usize>> = program
        .funcs
        .iter()
        .map(|func| {
            let mut callees: Vec<usize> = func
                .blocks
                .iter()
                .flat_map(|block| &block.ops)
                .filter_map(|&op| match &func.value(op).kind {
                    OpKind::Call {
                        callee: super::Callee::Direct(name),
                        ..
                    } => index.get(name.as_str()).copied(),
                    _ => None,
                })
                .collect();
            callees.sort_unstable();
            callees.dedup();
            callees
        })
        .collect();
    // Tarjan numbers a component after every component it reaches.
    let component = super::strongly_connected(&calls);
    let mut order: Vec<usize> = (0..program.funcs.len()).collect();
    order.sort_by_key(|&at| component[at]);
    order
}

/// A deterministic ordering, so one compiler on one input emits one program.
/// The values this function holds a reference to, in a stable order: what it
/// owns, and a parameter it *keeps* (`own::Map::owns`), which arrives owned.
///
/// **A kept parameter is not always handed on.** Its reference is meant for
/// the slot it is stored into, and where that store is its last use the store
/// takes it (a move). Where it is read again after -- a closure captures it
/// and a loop below still reads it -- the store retains instead, and the
/// parameter's own reference has to die where the parameter does. Leaving
/// parameters out here released it nowhere: one root a call, kept forever.
fn ordered(
    func: &Func,
    layouts: &[Layout],
    map: &own::Map,
    values: &rustc_hash::FxHashSet<ValueId>,
) -> Vec<ValueId> {
    let mut counted_values: Vec<ValueId> = values
        .iter()
        .copied()
        .filter(|value| {
            own::owned(func, layouts, *value)
                || (map.owns(*value) && own::counted(func, layouts, *value))
        })
        .collect();
    sort_releases(func, &mut counted_values);
    counted_values
}

/// The order of releases at one point: by value, and a region's handle
/// last. A handle's death resets its region, and another value dying at the
/// same point may be an object that region holds, whose own release reads its
/// header (`regions::place_cohorts`).
fn sort_releases(func: &Func, values: &mut [ValueId]) {
    values.sort_unstable_by_key(|value| {
        (
            matches!(
                func.values[value.0 as usize].ty,
                HirType::Managed(ManagedType::Region)
            ),
            *value,
        )
    });
}

/// What an inert function still owes: a reference on whatever it hands back.
///
/// Its caller is owed an owned reference, and every value inside was borrowed.
fn count_only_returns(func: &mut Func, layouts: &[Layout], summaries: &own::Summaries) -> Report {
    let mut report = Report::default();
    // Unless what it hands back is a parameter, which the caller is holding
    // already. See `own::Summaries::hands_back`.
    if summaries.hands_back(&func.name) || summaries.returns_from_the_stack(&func.name) {
        return report;
    }
    let returned: Vec<(usize, ValueId)> = func
        .blocks
        .iter()
        .enumerate()
        .filter_map(|(at, block)| match block.terminator {
            super::Terminator::Return(Some(value)) => Some((at, value)),
            _ => None,
        })
        .filter(|(_, value)| own::counted(func, layouts, *value))
        .collect();

    let mut blocks = std::mem::take(&mut func.blocks);
    for (at, value) in returned {
        let mut ops = std::mem::take(&mut blocks[at].ops);
        retain(func, &mut ops, value, &mut report);
        blocks[at].ops = ops;
    }
    func.blocks = blocks;
    report
}

// Over the line, and split further it would read worse. What follows is one
// decision made twice: what a block owes when it leaves the function, and what
// it owes on each edge. They share `moved`, `borrowed` and `crossing`, and
// separating them puts three sets through a signature to keep two halves of one
// rule apart.
#[allow(clippy::too_many_lines)]
fn insert_into(
    func: &mut Func,
    declared: Declared<'_>,
    summaries: &own::Summaries,
    quiet: &Quiet,
) -> Result<Report, liveness::Failure> {
    let layouts = declared.layouts;
    let mut report = Report::default();
    // Read before the blocks are taken out below, because `own::analyze` needs
    // them and an edge still has to ask what its successor receives.
    let receives: Vec<Vec<ValueId>> = func
        .blocks
        .iter()
        .map(|block| block.params.clone())
        .collect();
    let stores = |callee: &super::Callee| summaries.stores_of(callee);
    let mut live = liveness::analyze_with(func, &stores)?;
    let map = own::analyze(func, layouts, summaries, quiet, &mut live);
    let grown = super::appended_results::consumed_left_sides(func);
    let arriving = last_use::arriving(func);
    let frame_names = last_use::frame_names(func, &stores)?;
    let settled = Settled {
        map: &map,
        live: &live,
        grown: &grown,
        summaries,
        arriving: &arriving,
    };
    // Which blocks end the process in a terminal call (`ends_the_program`).
    // Read before the blocks are taken out, because an edge asks it of the
    // block it lands in.
    let terminal: Vec<bool> = func
        .blocks
        .iter()
        .map(|block| ends_the_program(func, summaries.exit, block))
        .collect();
    let blocks = std::mem::take(&mut func.blocks);
    let mut rebuilt = Vec::with_capacity(blocks.len());
    // Blocks created to hold an edge's releases. Appended after the originals,
    // so the ids of those do not move.
    let mut split_blocks: Vec<super::Block> = Vec::new();
    let original_count = blocks.len();

    for (index, block) in blocks.into_iter().enumerate() {
        let at = BlockId(u32::try_from(index).unwrap_or(0));
        let ends = terminal[index];
        let Counted {
            mut ops,
            moved,
            repackaged,
        } = count_ops(
            func,
            declared,
            at,
            &block.ops,
            &block.terminator,
            &settled,
            &mut report,
        );

        let early = if ends {
            rustc_hash::FxHashSet::default()
        } else {
            release_at_last_use(
                func,
                &settled,
                &Block {
                    at,
                    terminator: &block.terminator,
                    moved: &moved,
                    repackaged: &repackaged,
                    arriving: &arriving,
                    frame_names: &frame_names,
                    layouts,
                },
                &mut ops,
                &mut report,
            )
        };

        let edges = edges_of(&block.terminator);
        let mut terminator = block.terminator.clone();

        // A terminal reporter reads its arguments before ending the process.
        // Counts still held there need no cleanup after that call.
        if edges.is_empty() && !ends {
            // Leaving the function. What is returned is handed to the caller and
            // everything else is dropped -- and a value that is both is moved.
            let mut dying = ordered(func, layouts, &map, live.available(at));
            let here = map.null_in(at);
            dying.retain(|value| {
                !moved.contains(value)
                    && !early.contains(value)
                    && !map.borrowed(*value)
                    && !matches!(map.of(*value), Ownership::Unowned)
                    // Nothing to give back. See `own::Map::null_in`.
                    && !here.is_some_and(|proven| proven.contains(value))
                    && !map.closings().abandons(at, *value)
            });
            // Nothing is handed over where the caller holds the result on its
            // stack (`own::Summaries::returns_from_the_stack`): a count this
            // frame owns on it is simply given up here.
            let transfers: Vec<ValueId> = if summaries.returns_from_the_stack(&func.name) {
                Vec::new()
            } else {
                super::operands_of_terminator(&block.terminator)
                    .into_iter()
                    .filter(|value| own::counted(func, layouts, *value))
                    .collect()
            };
            for value in settle(&transfers, &mut dying) {
                retain(func, &mut ops, value, &mut report);
            }
            for value in dying {
                release_value(func, layouts, &map, at, &mut ops, value, &mut report);
            }
        } else {
            // With one edge it cannot be critical, so its work can go at the end
            // of this block; with more, each edge needs a block of its own.
            let single = edges.len() == 1;
            for (slot, (successor, args)) in edges.into_iter().enumerate() {
                // What this edge's own test proved: the block it lands in may
                // have other ways in, which a proof for the block must agree
                // with (a refusal's shared answer, `hir::destinations`).
                let proven = own::proves_null_by(func, &block.terminator, successor.0 as usize);
                // An edge into a block that ends the process gives nothing
                // back, as that block itself gives nothing back after its
                // terminal call: nothing runs after it, and what the block
                // reads is live into it, so never dying here. A function's
                // shared string-length throw is such a block for every guard
                // the function has, and every handle held to the end
                // (`own::held_to_the_end`) would otherwise be released on each
                // of those edges: cold code the per-guard throws never had.
                let ends = terminal[successor.0 as usize];
                let mut dying: Vec<ValueId> = ordered(func, layouts, &map, live.available(at))
                    .into_iter()
                    .filter(|value| {
                        !ends
                            && !live.live_in(successor).contains(value)
                            && !map.closings().abandons(successor, *value)
                            && !moved.contains(value)
                            && !early.contains(value)
                            && !map.borrowed(*value)
                            && !matches!(map.of(*value), Ownership::Unowned)
                            // Nothing to give back. See `nulls`.
                            //
                            // Indexed by the *successor*: this release is on
                            // the edge, and what the test proved is true on the
                            // far side of it. Asking about the block the branch
                            // is in gets nothing, because that is where the
                            // question was asked rather than answered.
                            && !proven.contains(value)
                            && !map
                                .null_in(successor)
                                .is_some_and(|proven| proven.contains(value))
                    })
                    .collect();
                // An edge hands its argument to a parameter, and a parameter
                // that is itself a crossing borrow keeps no count -- so
                // retaining for it would be a reference nothing gives back.
                let landed = &receives[successor.0 as usize];
                let transfers: Vec<ValueId> = args
                    .into_iter()
                    .enumerate()
                    .filter(|(slot, value)| {
                        own::counted(func, layouts, *value)
                            && !landed.get(*slot).is_some_and(|param| map.borrowed(*param))
                    })
                    .map(|(_, value)| value)
                    .collect();
                let retains = settle(&transfers, &mut dying);
                if retains.is_empty() && dying.is_empty() {
                    continue;
                }
                let mut edge_ops = Vec::new();
                if single {
                    for value in retains {
                        retain(func, &mut ops, value, &mut report);
                    }
                    for value in dying {
                        release_value(func, layouts, &map, at, &mut ops, value, &mut report);
                    }
                } else {
                    for value in retains {
                        retain(func, &mut edge_ops, value, &mut report);
                    }
                    for value in dying {
                        release_value(func, layouts, &map, at, &mut edge_ops, value, &mut report);
                    }
                    let landing = BlockId(
                        u32::try_from(original_count + split_blocks.len()).unwrap_or(u32::MAX),
                    );
                    // The arguments travel with the jump, so the split block
                    // forwards exactly what the edge carried.
                    let args = retarget(&mut terminator, slot, landing);
                    split_blocks.push(super::Block {
                        params: Vec::new(),
                        ops: edge_ops,
                        terminator: super::Terminator::Jump {
                            target: successor,
                            args,
                        },
                    });
                }
            }
        }

        rebuilt.push(super::Block {
            params: block.params,
            ops,
            terminator,
        });
    }

    rebuilt.extend(split_blocks);
    func.blocks = rebuilt;
    Ok(report)
}

/// Whether every use of a value is an `Erase` of it, or of a view of it (a
/// `Convert` to another counted type, the same object) -- or a read by a
/// runtime helper that keeps nothing: a foreign object only ever handed to
/// nts's own slots. `map.set(k, new NSObject())` is the shape,
/// whose temporary ARC gives back at the end of the statement, and which the
/// box this erasure replaced consumed.
///
/// **Precondition: every consumer of an erased value counts what it holds** --
/// a table's entry, an `unknown` local, a field, an array's element, a
/// promise's value each retain it -- so the platform never holds it without a
/// count, and giving the local's reference back at its last use is balanced.
/// What would break it is an erased value handed somewhere that does *not*
/// count; that leaves a dangling payload, not a late release. None is known
/// today. A delegate is handed to the platform itself, a use of another kind,
/// which keeps the block's end -- as does a handle any native call reads, a
/// props setter's receiver included, where the cost is only lateness.
fn only_erased(func: &Func, value: ValueId) -> bool {
    let mut erased = false;
    let mut views = vec![value];
    // Views can fan out, and a queue width says nothing about whether all
    // uses were examined. Each arena value is queued once, including cycles.
    let mut queued = rustc_hash::FxHashSet::from_iter([value]);
    while let Some(at) = views.pop() {
        if func
            .blocks
            .iter()
            .any(|block| super::operands_of_terminator(&block.terminator).contains(&at))
        {
            return false;
        }
        // The arena, not the blocks: this pass has the block it is rebuilding
        // out of `func.blocks`, and a use there is still a use.
        for (index, op) in func.values.iter().enumerate() {
            if matches!(op.kind, OpKind::Retain(_) | OpKind::Release(_))
                || !super::operands_of(&op.kind).contains(&at)
            {
                continue;
            }
            match &op.kind {
                OpKind::Erase { value: erasing, .. } if *erasing == at => erased = true,
                OpKind::Convert(_) | OpKind::FieldView { .. } if op.ty.counting().is_some() => {
                    let view = ValueId(u32::try_from(index).unwrap_or(u32::MAX));
                    if queued.insert(view) {
                        views.push(view);
                    }
                }
                // A runtime helper that keeps none of its arguments reads the
                // object and holds nothing (`runtime::keeps`) -- `nts_gobject_made`,
                // which a construction calls -- so nothing on the platform's
                // side can be holding it through that use.
                OpKind::Call {
                    callee: super::Callee::External(name),
                    ..
                } if super::runtime::keeps(name).is_some_and(<[usize]>::is_empty) => {}
                _ => return false,
            }
        }
    }
    erased
}

/// One block, as [`release_at_last_use`] reads it.
struct Block<'a> {
    at: BlockId,
    terminator: &'a super::Terminator,
    /// Values a store or a consuming call claimed the death of.
    moved: &'a rustc_hash::FxHashSet<ValueId>,
    /// Values an erasure took the reference of, with the erased value now
    /// holding it: what leans on the one leans on the other from there.
    repackaged: &'a rustc_hash::FxHashMap<ValueId, ValueId>,
    /// What every edge hands each block parameter. See [`last_use::arriving`].
    arriving: &'a rustc_hash::FxHashMap<ValueId, Vec<ValueId>>,
    /// The frame objects each value is another name for. See
    /// [`last_use::frame_names`].
    frame_names: &'a rustc_hash::FxHashMap<ValueId, Vec<ValueId>>,
    layouts: &'a [Layout],
}

/// Release each value that dies in this block right after its last use, and
/// say which were, so the block's end and its edges do not release them
/// again. See "Inside a block, a release follows the last use" above.
///
/// `ops` is the block as `count_ops` left it, retains and stores included: a
/// retain reads its value, so a release never lands before one.
fn release_at_last_use(
    func: &mut Func,
    settled: &Settled<'_>,
    block: &Block<'_>,
    ops: &mut Vec<ValueId>,
    report: &mut Report,
) -> rustc_hash::FxHashSet<ValueId> {
    let Settled { map, live, .. } = settled;
    let at = block.at;
    let proven_null = map.null_in(at);
    let mut pending: rustc_hash::FxHashSet<ValueId> = ordered(func, block.layouts, map, live.available(at))
        .into_iter()
        .filter(|value| {
            live.dies_in(at, *value)
                // A foreign object keeps the block's end. The platform may
                // hold it without a count -- `parser.delegate = delegate` is an
                // `assign` property -- and nothing here can see that. Unless
                // it only ever goes where nts holds it (`only_erased`).
                && (func.values[value.0 as usize].ty.counting().is_none() || only_erased(func, *value))
                && !block.moved.contains(value)
                && !map.borrowed(*value)
                && !matches!(map.of(*value), Ownership::Unowned)
                && !proven_null.is_some_and(|proven| proven.contains(value))
                && !map.closings().abandons(at, *value)
        })
        .collect();
    if pending.is_empty() {
        return pending;
    }
    let mut leaning = last_use::Leaning::new(
        func,
        last_use::Holding::Settled {
            map,
            moved: block.moved,
            repackaged: block.repackaged,
        },
        block.arriving,
        ops,
    );
    // Still needed when the block ends: what the terminator reads and what
    // leaves live, with everything either leans on.
    let mut needed: Vec<ValueId> = super::operands_of_terminator(block.terminator);
    needed.extend(live.live_out(at).iter().copied());
    for value in needed {
        for &held in leaning.of(value).iter() {
            pending.remove(&held);
            for named in block.frame_names.get(&held).into_iter().flatten() {
                pending.remove(named);
            }
        }
    }
    let stretches = map.closings().stretches(ops);
    let mut after: rustc_hash::FxHashMap<usize, Vec<ValueId>> = rustc_hash::FxHashMap::default();
    for (index, read) in last_use::last_uses(&mut leaning, block.frame_names, ops, &mut pending) {
        let index = last_use::released_after(func, ops, index);
        for value in read {
            let ty = &func.values[value.0 as usize].ty;
            after
                .entry(stretches.after(index, ty))
                .or_default()
                .push(value);
        }
    }
    // What is left arrived live and is read nowhere here: dead on entry.
    let mut released: rustc_hash::FxHashSet<ValueId> = pending.iter().copied().collect();
    let mut rebuilt = Vec::with_capacity(ops.len() + after.len());
    let mut on_entry: Vec<ValueId> = pending.into_iter().collect();
    sort_releases(func, &mut on_entry);
    for value in on_entry {
        release_value(func, block.layouts, map, at, &mut rebuilt, value, report);
    }
    for (index, op) in std::mem::take(ops).into_iter().enumerate() {
        rebuilt.push(op);
        if let Some(mut dying) = after.remove(&index) {
            sort_releases(func, &mut dying);
            for value in dying {
                released.insert(value);
                release_value(func, block.layouts, map, at, &mut rebuilt, value, report);
            }
        }
    }
    *ops = rebuilt;
    released
}

/// Whether a block ends the process: its last op is a terminal call
/// (`outcomes::Exit::terminates`), before `Unreachable`. Nothing runs after it,
/// so no count is given back in it, nor on an edge into it.
pub(super) fn ends_the_program(func: &Func, exit: Exit, block: &super::Block) -> bool {
    matches!(block.terminator, super::Terminator::Unreachable)
        && block
            .ops
            .last()
            .is_some_and(|last| exit.terminates(&func.value(*last).kind))
}

/// The edges leaving a block, each with the arguments it carries.
///
/// Arguments belong to an edge and not to the terminator: a branch's two arms
/// pass different things, and where a value's reference goes depends on which
/// arm runs. A `Branch` condition is a `bool` and so is never counted, which is
/// why it does not appear here.
fn edges_of(terminator: &super::Terminator) -> Vec<(BlockId, Vec<ValueId>)> {
    match terminator {
        super::Terminator::Jump { target, args } => vec![(*target, args.clone())],
        super::Terminator::Branch {
            then_target,
            then_args,
            else_target,
            else_args,
            ..
        } => vec![
            (*then_target, then_args.clone()),
            (*else_target, else_args.clone()),
        ],
        super::Terminator::Return(_)
        | super::Terminator::Unreachable
        | super::Terminator::FellThrough => Vec::new(),
    }
}

/// The old values of stores, by the store each is given back after: its own,
/// or, inside a stretch where a slot names what it does not count, the store
/// that ends it.
struct Replaced(
    rustc_hash::FxHashMap<usize, Vec<ValueId>>,
    own::taken_slots::Stretches,
);

impl Replaced {
    fn of(stretches: own::taken_slots::Stretches) -> Self {
        Self(rustc_hash::FxHashMap::default(), stretches)
    }

    /// What is given back after the store at `at`, which replaced `previous`.
    fn at(&mut self, func: &Func, at: usize, previous: Option<ValueId>) -> Vec<ValueId> {
        if let Some(previous) = previous {
            let after = self.1.after(at, &func.value(previous).ty);
            self.0.entry(after).or_default().push(previous);
        }
        self.0.remove(&at).unwrap_or_default()
    }
}

/// Count what an operation made.
///
/// The whole decision, read rather than made. `own::analyze` has already
/// settled what every value in this function holds, and the four predicates
/// that used to be consulted here -- each at its own site, each free to
/// disagree with the others -- are one answer now.
fn count_result(
    func: &mut Func,
    ops: &mut Vec<ValueId>,
    value: ValueId,
    holds: Ownership,
    report: &mut Report,
) {
    match holds {
        // Takes a reference of its own, here.
        Ownership::Copied => retain(func, ops, value, report),
        // Took one out of a slot instead of copying it, and the store that
        // overwrote the slot gives nothing back.
        Ownership::Taken => report.moves += 1,
        // Holds none: something else keeps it alive for as long as it is
        // used, so nothing releases this either.
        Ownership::Borrowed => report.borrows += 1,
        // Already holds one, or has no count to change.
        Ownership::Produced | Ownership::Unowned => {}
    }
}

/// One block's operations, with counting inserted around them.
fn count_ops(
    func: &mut Func,
    declared: Declared<'_>,
    at: BlockId,
    original: &[ValueId],
    terminator: &super::Terminator,
    settled: &Settled<'_>,
    report: &mut Report,
) -> Counted {
    let layouts = declared.layouts;
    let Settled { map, live, .. } = settled;
    // Read the original operations before rewriting them. A counted array
    // overwrite can replace its scalar index but still reads the same owners.
    let reads = own::LastReads::of(func, original, terminator).closing(original, map.closings());
    let mut replaced = Replaced::of(map.closings().stretches(original));
    let mut ops = Vec::with_capacity(original.len());
    let mut moved = rustc_hash::FxHashSet::default();
    let mut repackaged = rustc_hash::FxHashMap::default();
    let mut transfers = StoreMoves::default();
    let mut slots = MovedSlots::of(
        (settled.summaries, layouts),
        (map, live),
        settled.arriving,
        (at, original, terminator),
    );

    for (index, value) in original.iter().enumerate() {
        let kind = func.values[value.0 as usize].kind.clone();

        // `a + b` where `a` is owned and dies here.
        //
        // A string is a header and its units inline, sized to fit, so `+`
        // allocates a whole new one and copies both sides -- and a loop that
        // builds a string one piece at a time therefore allocates once per
        // piece and copies O(n^2) units. That is `out += c` per code point,
        // which is what a decoder writes, and it is the whole of `node-utf8`.
        //
        // Nothing about the language requires it. If this function owns the
        // left side and nobody reads it after this, the reference can move into
        // the call and the runtime can write into the string it was given.
        // `nts_str_append` decides that at run time by the count, because a
        // static proof of ownership is not a proof of *uniqueness* -- the
        // string may have been stored somewhere earlier -- and the check is one
        // load against a word already in cache.
        //
        // The guards are the ones [`hand_over`] uses, for the same reasons
        // ([`dies_here`]).
        if let OpKind::Binary {
            op: super::BinOp::Concat,
            lhs,
            rhs,
        } = &kind
            && own::counted(func, layouts, *lhs)
            && dies_here(func, layouts, settled, at, &reads, index, *lhs)
            && !slots.read_after(func, index, *lhs)
            && moved.insert(*lhs)
        {
            let (lhs, rhs) = (*lhs, *rhs);
            func.values[value.0 as usize].kind = OpKind::Call {
                callee: super::Callee::External("nts_str_append".to_owned()),
                args: vec![lhs, rhs],
                frame: None,
            };
            report.moves += 1;
            ops.push(*value);
            continue;
        }

        // `a + b` whose `a` the arm above did not move: made with room where
        // only an append that takes it over reads it ([`with_room`]).
        with_room(func, settled, *value, &kind);

        // A helper that takes ownership of an argument is a store with a
        // different spelling, and owes exactly what a store owes: move the
        // reference in if the value dies here, take one of its own if it does
        // not. See `consumes`.
        if !map.hands_over(*value).is_empty() {
            let place = (at, index, &reads);
            let taking = (&mut slots, &mut moved);
            for given in hand_over(func, layouts, settled, place, *value, taking, report) {
                retain(func, &mut ops, given, report);
            }
            ops.push(*value);
            continue;
        }

        // A store takes its own reference to what it stores, and gives up the
        // one the slot was already holding.
        //
        // The order is load-old, retain-new, store, release-old, and it is that
        // order for one reason: `o.x = o.x` must not free the object between
        // reading it and writing it back. Releasing after the store makes the
        // self-assignment a no-op instead of a use-after-free.
        //
        // A store writing over a zero skips the load and the release: there is
        // nothing in the slot to give up. Every store an object literal or a
        // constructor makes is one of those.
        // Asked of the *slot*, not of the new value. `counted` says no to a
        // constant null -- rightly, since storing one takes no reference -- and
        // guarding the whole branch on it meant `x.f = null` skipped the load
        // and release of what `x.f` was holding. Every reference nulled out of
        // a field leaked, in every program, under naive counting too.
        //
        // `popDiskFrom` ends `top.next = null`, so `awfy-towers` leaked a disk
        // per move: 8191 of them, in the worst row in the benchmark table.
        if let OpKind::FieldSet { value: stored, .. }
        | OpKind::ArraySet { value: stored, .. }
        | OpKind::GlobalSet { value: stored, .. } = &kind
            && func.values[stored.0 as usize].ty.is_counted()
        {
            // Nothing to give back when the slot's reference has already
            // been taken out of it by a load above, and nothing to give back
            // when the slot was still zero.
            let previous = if map.settles(*value) || map.initializes(*value) {
                None
            } else {
                load_slot(func, declared, &mut ops, *value, &kind)
            };
            // Storing is a hand-off like any other, so it can be a move: if the
            // value dies in this block it will be released after its last read
            // there, and the slot may as well take the reference the local was
            // holding, where it holds it that long (`own::moved_slots`).
            //
            // At most one store per value claims the death, and it claims it
            // before the terminator gets a chance to -- which is why `moved` is
            // subtracted from the dying set before transfers are settled. Two
            // consumers cancelling against one death would release once and
            // hand out two references.
            // `owned` is not redundant with `dies_in`. A parameter is borrowed,
            // so it is never in a release set at all -- there is no release to
            // cancel against, and skipping the retain would hand the slot a
            // reference the caller is still counting as its own.
            // A *frame* object has no count to hand over, and no store can
            // take over the duty of giving its fields back.
            //
            // Its storage ends with the frame whatever points at it -- escape
            // analysis is what guarantees nothing outlives it -- so a retain
            // would change nothing and a move would be a lie. Treating it as
            // moved dropped the duty on the floor: the container's own release
            // loads the field and releases the *pointer*, which returns
            // immediately for an immortal object, and the references the frame
            // object was holding were never given up. A cell holding a string,
            // captured by a closure, leaked the string exactly this way.
            if !own::counted(func, layouts, *stored) {
                // A null takes no reference of its own, and the slot has
                // already given up what it held.
            } else if matches!(
                func.values[stored.0 as usize].kind,
                OpKind::ObjectNew { frame: true, .. }
            ) {
                // Neither: its fields are released where its frame ends.
            } else if (own::owned(func, layouts, *stored) || map.owns(*stored))
                // A borrow has no reference to give away. `crossing` says
                // nothing releases this value and no edge retains for it, and
                // a store claiming the move is a third rule disagreeing with
                // both -- the slot ends up holding a reference nobody counted.
                //
                // That is not a hypothetical either. `aCellPerIteration`
                // stores its `sum` cell into a fresh closure once per
                // iteration; the store moved and the loop's back edge retained
                // to make up for it. The moment the edge stopped retaining --
                // because the value carrying the cell had become a borrow --
                // the closure and the frame both gave back one reference for
                // the one that was left, and the answer came out 4 where node
                // says 9.
                && !map.borrowed(*stored)
                // A value held for the store that ends its take keeps its
                // count until there.
                && !map.closings().holds(*stored)
                && live.dies_in(at, *stored)
                && slots.keeps(func, index, *stored)
                && transfers.take(func, layouts, &kind, *stored, &mut moved, report)
            {
                slots.stored(func, index, *stored);
                report.moves += 1;
            } else {
                retain(func, &mut ops, *stored, report);
            }
            ops.push(*value);
            for previous in replaced.at(func, index, previous) {
                release(func, &mut ops, previous, report);
            }
            continue;
        }
        ops.push(*value);

        // An erasure is a hand-off too. `erase %5` of a reference makes a
        // second name for the same object that takes a count of its own, so
        // where `%5` dies at the erasure the count is the one `%5` was holding:
        // a retain of the erased value and a release of `%5`, both on one
        // object with nothing between, are a move. Unerasing back to a
        // reference is the same. The guards are the hand-over arm's, for its
        // reasons; and a view of `%5` read after the erasure leans on the
        // erased value from here (`Block::repackaged`).
        //
        // A tuple of unlike references is an array of erased values, and each
        // element stored into one paid the pair: `tests/memory/tuple-cycle`
        // counted 40 operations for an ideal of 20 (2026-10-22).
        //
        // A runtime helper that hands back its first argument
        // (`own::runtime_hands_back`: `fill`, `reverse`, `Map#set`, ...) makes
        // a second name the same way, and pays the same pair where the
        // argument dies at the call: `new Array(3).fill(null)` retained the
        // filled array and released the new one, the same object
        // (`tests/memory/pile-shuffle`'s constructor, 19 operations to 17).
        //
        // A counted foreign object moves only where every use is an erasure
        // (`only_erased`), the rule its release keeps: otherwise the platform
        // may hold it uncounted, and its release waits for the block's end,
        // which the erased value's own last use would not.
        if matches!(map.of(*value), Ownership::Copied)
            && let Some(source) = another_name_for(&kind)
            && own::counted(func, layouts, source)
            && (func.values[source.0 as usize].ty.counting().is_none() || only_erased(func, source))
            && dies_here(func, layouts, settled, at, &reads, index, source)
            && moved.insert(source)
        {
            repackaged.insert(source, *value);
            slots.renamed(func, source, *value);
            report.moves += 1;
            continue;
        }

        count_result(func, &mut ops, *value, map.of(*value), report);
    }
    debug_assert!(replaced.0.is_empty(), "a stretch ended at no store");
    Counted {
        ops,
        moved,
        repackaged,
    }
}

/// A concatenation whose `a` is not moved (`count_ops`'s first arm) and whose
/// answer only an append that takes it over reads: the first link of a chain,
/// `name + ":"` in `${name}:${id}` (`settled.grown`). Made with room
/// (`nts_str_concat_grown`, `nts_str_append`'s non-consuming twin), the appends
/// after it write in place, where `nts_concat`'s exact string made the first of
/// them grow it: a second allocation and a second copy of everything before
/// it. Its operands are read as a concatenation reads them, so nothing else
/// the counting does changes.
fn with_room(func: &mut Func, settled: &Settled<'_>, value: ValueId, kind: &OpKind) {
    if let OpKind::Binary {
        op: super::BinOp::Concat,
        lhs,
        rhs,
    } = kind
        && settled.grown.contains(&value)
    {
        func.values[value.0 as usize].kind = OpKind::Call {
            callee: super::Callee::External("nts_str_concat_grown".to_owned()),
            args: vec![*lhs, *rhs],
            frame: None,
        };
    }
}

/// What one block's counting reads from the rest of the function.
///
/// The ownership map, which says what every value holds; liveness, which says
/// where a value's range ends; and which concatenations only an append that
/// takes them over reads ([`appended_results::consumed_left_sides`]), which
/// are made with room. Everything else this pass used to consult is inside the
/// map.
///
/// [`appended_results::consumed_left_sides`]: super::appended_results::consumed_left_sides
struct Settled<'a> {
    map: &'a own::Map,
    live: &'a liveness::Liveness,
    grown: &'a std::collections::BTreeSet<ValueId>,
    summaries: &'a own::Summaries,
    /// What every edge hands each block parameter. See [`last_use::arriving`].
    arriving: &'a rustc_hash::FxHashMap<ValueId, Vec<ValueId>>,
}

/// What counting one block produced.
struct Counted {
    ops: Vec<ValueId>,
    /// Values handed to a slot, which claimed their death.
    ///
    /// The one decision still made here rather than read off the map: at most
    /// one store per value may claim a death, and which store gets it depends
    /// on the order the block is walked in.
    moved: rustc_hash::FxHashSet<ValueId>,
    /// Values an erasure took the reference of, with the erased value that
    /// holds it now. Each is in `moved` as well.
    repackaged: rustc_hash::FxHashMap<ValueId, ValueId>,
}

/// Store moves transfer a local's count to its container. Moving every local
/// into a cycle leaves no root to decrement, so the cycle collector never
/// sees the abandoned graph. Keep a count where a move closes that cycle.
///
/// This follows only this block's transfers and same-pointer views, not heap
/// aliases. Exhaustion keeps the counted fallback for the remaining stores.
struct StoreMoves {
    into: rustc_hash::FxHashMap<ValueId, Vec<ValueId>>,
    budget: usize,
    exhausted: bool,
}

impl Default for StoreMoves {
    fn default() -> Self {
        Self {
            into: rustc_hash::FxHashMap::default(),
            budget: 32_768,
            exhausted: false,
        }
    }
}

impl StoreMoves {
    fn take(
        &mut self,
        func: &Func,
        layouts: &[Layout],
        store: &OpKind,
        value: ValueId,
        moved: &mut rustc_hash::FxHashSet<ValueId>,
        report: &mut Report,
    ) -> bool {
        let was_exhausted = self.exhausted;
        let take = !moved.contains(&value)
            && self.admit(func, layouts, store, value)
            && moved.insert(value);
        report.move_budget_exhaustions += usize::from(!was_exhausted && self.exhausted);
        take
    }

    fn spend(&mut self) -> Option<()> {
        if let Some(left) = self.budget.checked_sub(1) {
            self.budget = left;
            Some(())
        } else {
            self.exhausted = true;
            None
        }
    }

    fn name(&mut self, func: &Func, mut value: ValueId) -> Option<ValueId> {
        loop {
            self.spend()?;
            value = match func.values[value.0 as usize].kind {
                OpKind::Convert(inner)
                | OpKind::FieldView { value: inner, .. }
                | OpKind::Erase { value: inner, .. }
                | OpKind::Unerase { value: inner, .. } => inner,
                _ => return Some(value),
            };
        }
    }

    fn admit(&mut self, func: &Func, layouts: &[Layout], store: &OpKind, value: ValueId) -> bool {
        let container = match store {
            OpKind::FieldSet { object, .. } => *object,
            OpKind::ArraySet { array, .. } => *array,
            // A global remains an external root. A frame container likewise
            // retains its explicit field walk even when its contents move.
            _ => return true,
        };
        if !own::counted(func, layouts, container) {
            return true;
        }
        let Some(source) = self.name(func, value) else {
            return false;
        };
        let Some(container) = self.name(func, container) else {
            return false;
        };
        let mut pending = vec![container];
        let mut seen = rustc_hash::FxHashSet::default();
        while let Some(next) = pending.pop() {
            if self.spend().is_none() {
                return false;
            }
            if next == source {
                return false;
            }
            if seen.insert(next) {
                pending.extend(self.into.get(&next).into_iter().flatten().copied());
            }
        }
        self.into.entry(source).or_default().push(container);
        true
    }
}

/// The value an operation answers another name for: what an erasure or an
/// unerasure wraps, and the first argument of a runtime helper that hands it
/// back.
fn another_name_for(kind: &OpKind) -> Option<ValueId> {
    match kind {
        OpKind::Erase { value, .. } | OpKind::Unerase { value, .. } => Some(*value),
        OpKind::Call {
            callee: super::Callee::External(name),
            args,
            ..
        } if own::runtime_hands_back(name) => args.first().copied(),
        _ => None,
    }
}

/// Rename a runtime append whose left side survives it -- read again, or not
/// this function's to give -- to its non-consuming twin
/// (`own::non_consuming_twin`), where the handover would otherwise retain it,
/// and say whether it did. As `+` stays `nts_concat` where `nts_str_append`
/// would need the left side to die: a rename, so nothing is retained, nothing
/// handed over, no live range moves, and the string that survives is never
/// written.
fn twin_instead(func: &mut Func, value: ValueId, given: ValueId) -> bool {
    let OpKind::Call {
        callee: super::Callee::External(name),
        args,
        frame,
    } = &func.values[value.0 as usize].kind
    else {
        return false;
    };
    let Some(twin) = own::non_consuming_twin(name) else {
        return false;
    };
    if args.first() != Some(&given) {
        return false;
    }
    let (args, frame) = (args.clone(), *frame);
    func.values[value.0 as usize].kind = OpKind::Call {
        callee: super::Callee::External(twin.to_owned()),
        args,
        frame,
    };
    true
}

/// The values `call` takes over a count of that have none to give it, after
/// moving those that do.
fn hand_over(
    func: &mut Func,
    layouts: &[Layout],
    settled: &Settled<'_>,
    (at, index, reads): (BlockId, usize, &own::LastReads),
    call: ValueId,
    (slots, moved): (&mut MovedSlots<'_>, &mut rustc_hash::FxHashSet<ValueId>),
    report: &mut Report,
) -> Vec<ValueId> {
    let handed_over = settled.map.hands_over(call);
    let mut owed = Vec::new();
    for &given in handed_over {
        if !own::counted(func, layouts, given) {
            continue;
        }
        // `dies_in` says the value's last read is somewhere in this block, not
        // that it is *here*. `new Node(i)` hands `node` to a constructor that
        // keeps it, and the very next line reads `node.next` ([`dies_here`]).
        // Nor can the count go where only something leaning on the value is
        // read again, or where the callee reads the value beside it: what the
        // callee did with the count is its own affair (`own::moved_slots`).
        //
        // A runtime append whose left side survives it calls its non-consuming
        // twin instead ([`twin_instead`]).
        if dies_here(func, layouts, settled, at, reads, index, given)
            && !slots.read_after(func, index, given)
            && !slots.read_beside(func, index, given, handed_over)
            && moved.insert(given)
        {
            report.moves += 1;
        } else if !twin_instead(func, call, given) {
            owed.push(given);
        }
    }
    owed
}

/// Whether the reference `given` holds can be handed on by the operation at
/// `index` in the block: this function holds it, and nothing after reads it.
///
/// `dies_in` says the value's last read is somewhere in this block, not that it
/// is *here*, so the operations after this one and the terminator are checked
/// too, through the block's [`own::LastReads`]. Handing over a reference that is read again afterwards leaves the
/// caller using something it no longer holds. In `cycles` that made every
/// self-cycle uncollectable rather than dangling: the object's only reference
/// became the one inside itself, so no count ever fell, no candidate was ever
/// buffered, and a hundred objects a run leaked in silence.
///
/// `owned` or `owns`, because a parameter is borrowed and never in a release
/// set, so there is no release to cancel against; and not `borrowed`, which
/// has no reference to give away.
fn dies_here(
    func: &Func,
    layouts: &[Layout],
    settled: &Settled<'_>,
    at: BlockId,
    reads: &own::LastReads,
    index: usize,
    given: ValueId,
) -> bool {
    let Settled { map, live, .. } = settled;
    (own::owned(func, layouts, given) || map.owns(given))
        && !map.borrowed(given)
        && live.dies_in(at, given)
        && !reads.read_after(index, given)
}

/// What the *program* declares, as opposed to what a function computed.
///
/// The two travel together because they answer one question — the type of a
/// slot — for the three kinds of storage there are. Bundled rather than passed
/// side by side so that adding the second did not give `count_ops` an eighth
/// parameter.
#[derive(Clone, Copy)]
struct Declared<'a> {
    layouts: &'a [Layout],
    /// The declared type of each global, by index in `Program::globals`.
    globals: &'a [HirType],
}

/// The type a layout declares for one of its fields.
///
/// `None` where the object's type has no layout here, which leaves the caller
/// with the stored value's type -- the old answer, and right whenever the store
/// is not an upcast.
fn field_declared(layouts: &[Layout], object: &HirType, field: u32) -> Option<HirType> {
    let HirType::Managed(ManagedType::Object(ty)) = object else {
        return None;
    };
    layouts
        .iter()
        .find(|layout| layout.types.contains(ty))?
        .fields
        .get(field as usize)
        .map(|held| held.ty.clone())
}

/// Validate a counted write's index and make an empty slot if it appends.
fn writable_array_slot(
    func: &mut Func,
    ops: &mut Vec<ValueId>,
    array: ValueId,
    index: ValueId,
) -> ValueId {
    let word = HirType::Int {
        signed: false,
        bits: 32,
    };
    let (helper, index_ty) = if super::array_index_fits_word(&func.value(index).ty) {
        ("nts_check_or_grow_fn", word.clone())
    } else {
        ("nts_slot_or_grow_fn", HirType::NUMBER)
    };
    let origin = func.value(index).origin.clone();
    let index = if func.value(index).ty == index_ty {
        index
    } else {
        let converted = ValueId(u32::try_from(func.values.len()).unwrap_or(u32::MAX));
        func.values.push(Op {
            kind: OpKind::Convert(index),
            ty: index_ty,
            origin: origin.clone(),
        });
        ops.push(converted);
        converted
    };
    let slot = ValueId(u32::try_from(func.values.len()).unwrap_or(u32::MAX));
    func.values.push(Op {
        kind: OpKind::Call {
            callee: super::Callee::External(helper.to_owned()),
            args: vec![array, index],
            frame: None,
        },
        ty: word,
        origin,
    });
    ops.push(slot);
    slot
}

/// Read what a slot holds, so that the store about to overwrite it can give up
/// the reference it was keeping.
///
/// The load takes over the slot's reference rather than making one of its own --
/// a move, like every other hand-off here -- so it is not retained, and the
/// release that follows the store is what consumes it.
fn load_slot(
    func: &mut Func,
    declared: Declared<'_>,
    ops: &mut Vec<ValueId>,
    store_id: ValueId,
    store: &OpKind,
) -> Option<ValueId> {
    // The type of the *slot*, not of the value about to go into it.
    //
    // They differ exactly when the store is an upcast, which is ordinary: a
    // `WritableLike` global holding a `StandardStream`, an `Entry[]` holding an
    // `Extended`. Taking the stored value's type gave the load a type the
    // storage does not have, and the C backend wrote it out:
    //
    //     static NtsObj_WritableLike * stdout = 0;
    //     NtsObj_StandardStream * v1506;
    //     v1506 = stdout;                       /* error */
    //
    // Uncounted builds of the same five modules compile, because nothing reads
    // the slot back there -- the save-temporary is the only construct that
    // does. `assert`, `console`, `fs`, `readline` and `util`, found by the node
    // lane running the counted lane over every building module for the first
    // time.
    let (kind, ty, origin) = match store {
        OpKind::FieldSet {
            object,
            field,
            value,
        } => (
            OpKind::FieldGet {
                object: *object,
                field: *field,
            },
            field_declared(declared.layouts, &func.values[object.0 as usize].ty, *field)
                .unwrap_or_else(|| func.values[value.0 as usize].ty.clone()),
            func.values[value.0 as usize].origin.clone(),
        ),
        // A global is never "initializing": `module#init` writes over the
        // static's initial value, and every later store writes over whatever
        // the last one left. So the load and the release always happen, and
        // giving up an absent value has to be free -- which it is, because
        // releasing a null pointer and releasing an `undefined` tag are both
        // defined to do nothing.
        OpKind::GlobalSet { global, value } => (
            OpKind::GlobalGet(*global),
            declared
                .globals
                .get(*global as usize)
                .cloned()
                .unwrap_or_else(|| func.values[value.0 as usize].ty.clone()),
            func.values[value.0 as usize].origin.clone(),
        ),
        // **An array created *uninitialized* has nothing in its slots to give
        // back**, and reading one to release it is a wild pointer.
        //
        // `nts_array_new_uninitialized` says so in its own comment: the
        // invariant is "every slot is written", and `NTS_POISON` fills the
        // storage with `0xA5` precisely so that a slot nobody wrote stops
        // reading as zero. This pass was *reading* every slot before writing
        // it, so the invariant was false in the one build where the values are
        // pointers -- and `nts_release` of whatever the allocator last left
        // there decrements a header that belongs to something else.
        //
        // It looked benign for a long time because a *fresh* page is zero and
        // `nts_release(NULL)` returns, which is exactly the measurement quoted
        // in that comment. A reused allocation is not zero.
        //
        //     const ys = xs.map((s) => s + "!");
        //     ys[0]                                    freed memory, under `rc`
        //
        // Data-dependent, which is what made it look like three unrelated
        // shapes: `ys.join(",")` and `ys.length` pass because they read the
        // storage inside the runtime rather than handing an element back.
        //
        // The test is deliberately **syntactic** -- the array operand is
        // *directly* the `ArrayNew` -- rather than a claim about every path
        // that could reach one. Where an uninitialised array is filled
        // somewhere this cannot see, the release comes back and is as correct
        // as it was; where it is filled here, it is filled once per slot by
        // construction, which is what the flag means.
        OpKind::ArraySet { array, .. }
            if matches!(
                func.values[array.0 as usize].kind,
                OpKind::ArrayNew {
                    fill: ArrayFill::Uninitialized,
                    ..
                }
            ) =>
        {
            return None;
        }
        OpKind::ArraySet {
            array,
            index,
            value,
            checked,
        } => {
            // The array may grow and move its storage here. Use the validated
            // index for both accesses and let each read the current storage.
            let (index, checked) = if *checked && super::array_write_may_grow(func, *array) {
                let slot = writable_array_slot(func, ops, *array, *index);
                func.values[store_id.0 as usize].kind = OpKind::ArraySet {
                    array: *array,
                    index: slot,
                    value: *value,
                    checked: false,
                };
                (slot, false)
            } else {
                (*index, *checked)
            };
            let ty = match &func.value(*array).ty {
                HirType::Managed(ManagedType::Array(element) | ManagedType::View(element)) => {
                    (**element).clone()
                }
                _ => func.value(*value).ty.clone(),
            };
            (
                OpKind::ArrayGet {
                    array: *array,
                    index,
                    checked,
                },
                ty,
                func.value(*value).origin.clone(),
            )
        }
        _ => return None,
    };
    let id = ValueId(u32::try_from(func.values.len()).unwrap_or(u32::MAX));
    func.values.push(Op { kind, ty, origin });
    ops.push(id);
    Some(id)
}

/// Cancel each transfer against a death of the same value, leaving the transfers
/// that still need a retain. What is cancelled is a move.
fn settle(transfers: &[ValueId], dying: &mut Vec<ValueId>) -> Vec<ValueId> {
    let mut retains = Vec::new();
    for value in transfers {
        if let Some(at) = dying.iter().position(|d| d == value) {
            // Passed on and dying here: the consumer takes the reference this
            // function already holds, so neither operation is emitted. One
            // death cancels one transfer, which is what makes `f(v, v)` right.
            dying.remove(at);
        } else {
            retains.push(*value);
        }
    }
    retains
}

/// Send one edge through a new block, and hand back the arguments it carried.
///
/// The arguments move to the new block's jump: they are read where control
/// actually leaves, and the values are still available there because the block
/// they came from dominates it. The edge is named by position rather than by
/// target, because a branch can name one block on both arms and those two edges
/// are not interchangeable.
fn retarget(terminator: &mut super::Terminator, slot: usize, to: BlockId) -> Vec<ValueId> {
    match terminator {
        super::Terminator::Jump { target, args } => {
            *target = to;
            std::mem::take(args)
        }
        super::Terminator::Branch {
            then_target,
            then_args,
            else_target,
            else_args,
            ..
        } => {
            if slot == 0 {
                *then_target = to;
                std::mem::take(then_args)
            } else {
                *else_target = to;
                std::mem::take(else_args)
            }
        }
        super::Terminator::Return(_)
        | super::Terminator::Unreachable
        | super::Terminator::FellThrough => Vec::new(),
    }
}

fn retain(func: &mut Func, ops: &mut Vec<ValueId>, value: ValueId, report: &mut Report) {
    let origin = func.values[value.0 as usize].origin.clone();
    let id = ValueId(u32::try_from(func.values.len()).unwrap_or(u32::MAX));
    func.values.push(Op {
        kind: OpKind::Retain(value),
        ty: HirType::Void,
        origin,
    });
    ops.push(id);
    report.retains += 1;
}

/// Give up what a value holds, at the point its live range ends.
///
/// For a heap object that is one call, and the runtime walks the fields. A frame
/// object has no count to reach zero and no destruction to trigger, so the walk
/// is emitted here instead: load each reference field and release it. Same work,
/// decided at compile time rather than read off a descriptor at run time.
fn release_value(
    func: &mut Func,
    layouts: &[Layout],
    map: &own::Map,
    at: BlockId,
    ops: &mut Vec<ValueId>,
    value: ValueId,
    report: &mut Report,
) {
    // A call a region serves answers something its region made: immortal, and
    // given back by the region's reset (`regions`). It is tracked like any
    // owned value -- a walk of the result borrows from it -- and only its
    // release differs: there is nothing to give back.
    if matches!(
        &func.values[value.0 as usize].kind,
        OpKind::Call { callee: super::Callee::Direct(name), .. } if super::regions::is_clone(name)
    ) {
        return;
    }
    if !matches!(
        func.values[value.0 as usize].kind,
        OpKind::ObjectNew { frame: true, .. }
    ) {
        release(func, ops, value, report);
        return;
    }
    let origin = func.values[value.0 as usize].origin.clone();
    for field in own::reference_fields(func, layouts, value) {
        // A slot that only ever holds a null or another frame object has
        // nothing to give back, and loading it to release it is a load, a call
        // and a branch to decide nothing. See `own::Map::inert`.
        if map.inert(value, field) || map.still_zero(at, value, field) {
            continue;
        }
        let ty = field_type(func, layouts, value, field);
        let loaded = ValueId(u32::try_from(func.values.len()).unwrap_or(u32::MAX));
        func.values.push(Op {
            kind: OpKind::FieldGet {
                object: value,
                field,
            },
            ty,
            origin: origin.clone(),
        });
        ops.push(loaded);
        release(func, ops, loaded, report);
    }
}

/// The declared type of one field, so the load that reads it is typed.
fn field_type(func: &Func, layouts: &[Layout], value: ValueId, field: u32) -> HirType {
    let HirType::Managed(ManagedType::Object(id)) = &func.values[value.0 as usize].ty else {
        return HirType::Void;
    };
    layouts
        .iter()
        .find(|layout| layout.types.contains(id))
        .and_then(|layout| layout.fields.get(field as usize))
        .map_or(HirType::Void, |field| field.ty.clone())
}

fn release(func: &mut Func, ops: &mut Vec<ValueId>, value: ValueId, report: &mut Report) {
    let origin = func.values[value.0 as usize].origin.clone();
    let id = ValueId(u32::try_from(func.values.len()).unwrap_or(u32::MAX));
    func.values.push(Op {
        kind: OpKind::Release(value),
        ty: HirType::Void,
        origin,
    });
    ops.push(id);
    report.releases += 1;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hir::{Absent, Block, Callee, Terminator};
    use nts_diagnostics::{Location, SourceId, Span};
    use nts_semantic_schema::Origin;

    fn origin() -> Origin {
        Origin::source(Location {
            file: SourceId(0),
            span: Span::new(0, 1),
        })
    }

    fn op(kind: OpKind, ty: HirType) -> Op {
        Op {
            kind,
            ty,
            origin: origin(),
        }
    }

    fn call(name: &str, args: Vec<ValueId>, ty: HirType) -> Op {
        op(
            OpKind::Call {
                callee: Callee::External(name.to_owned()),
                args,
                frame: None,
            },
            ty,
        )
    }

    fn number() -> HirType {
        HirType::Float { bits: 64 }
    }

    fn string() -> HirType {
        HirType::Managed(ManagedType::String)
    }

    /// `f(n) { %1 = make(n); %2 = <reads %1>; %3 = later(); return %3 }`, with
    /// `reads` building %2 from %1 as the caller says.
    fn straight(reads: Op, later: Vec<ValueId>) -> Program {
        let values = vec![
            op(OpKind::Param(0), number()),                           // %0
            call("nts_number_to_string", vec![ValueId(0)], string()), // %1  owned
            reads,                                                    // %2
            call("later", later, number()),                           // %3
        ];
        let func = Func {
            name: "f".to_owned(),
            params: vec![crate::hir::Param {
                name: "n".to_owned(),
                ty: number(),
                origin: origin(),
                known: crate::hir::facts::Facts::TOP,
                written: None,
                shape: crate::hir::ParamShape::Ordinary,
            }],
            return_type: number(),
            values,
            blocks: vec![Block {
                params: Vec::new(),
                ops: vec![ValueId(0), ValueId(1), ValueId(2), ValueId(3)],
                terminator: Terminator::Return(Some(ValueId(3))),
            }],
            origin: origin(),
            exported: true,
            raises: false,
            initializes_receiver: false,
            async_result: None,
            frame: None,
            abstract_declaration: false,
            obligations: Vec::new(),
            exact: rustc_hash::FxHashMap::default(),
            written_return: None,
            result_absent: crate::hir::Absent::Impossible,
            validation: None,
            written_return_elements: Vec::new(),
        };
        Program {
            funcs: vec![func],
            ..Program::default()
        }
    }

    /// A frame object read only through another name for it -- a block
    /// parameter two edges on -- gives its fields back after that read, not on
    /// entry to the block: `cell = { value: s }; jump b1(cell); b1(c): jump
    /// b2(c); b2(d): read(d)`.
    ///
    /// **A guard, not a witness.** A read of the name itself was already held
    /// by `Leaning`, which follows what each edge hands a parameter, and this
    /// passes with `frame_names` emptied. What the fix added is the read of a
    /// *load* through the name, borrowed -- `d.value` into a concat -- and a
    /// function built here gets that load retained by `own`, which takes the
    /// hazard away. The witness is the program that showed it,
    /// blockers/a-captured-let-read-after-a-bound-for-each, whose run
    /// against V8 is the Chromium lane's live-list vector.
    ///
    /// The Chromium lane's live-list vector, reduced: a `let` captured by a
    /// `forEach` callback is a frame cell, the inlined walk carries it through
    /// block parameters, and `visited + " left "` after it read freed bytes
    /// from another literal (2026-10-07). Liveness kept the cell
    /// live into the block through its name (`object_names_with`); the release
    /// inside the block looked for a read of the cell itself, found none, and
    /// gave its fields back on entry.
    #[test]
    fn a_frame_object_read_through_a_block_parameter_is_released_after_the_read() {
        let cell = HirType::Managed(ManagedType::Object(nts_semantic_schema::TypeId(1)));
        let values = vec![
            op(OpKind::Param(0), number()),                           // %0
            call("nts_number_to_string", vec![ValueId(0)], string()), // %1  owned
            op(
                OpKind::ObjectNew {
                    frame: true,
                    region: None,
                },
                cell.clone(),
            ), // %2  the cell
            op(
                OpKind::FieldSet {
                    object: ValueId(2),
                    field: 0,
                    value: ValueId(1),
                },
                HirType::Void,
            ), // %3
            op(OpKind::BlockParam(0), cell.clone()),                  // %4  another name
            op(OpKind::BlockParam(0), cell),                          // %5  and a third
            call("read", vec![ValueId(5)], number()),                 // %6  reads it
        ];
        let mut program = straight(op(OpKind::Param(0), number()), Vec::new());
        program.layouts = vec![Layout {
            types: vec![nts_semantic_schema::TypeId(1)],
            name: "Cell".to_owned(),
            interfaces: Vec::new(),
            fields: vec![crate::hir::Field {
                name: "value".to_owned().into(),
                ty: string(),
                readonly: false,
                declared_by: None,
                written: None,
            }],
            methods: std::collections::BTreeMap::new(),
            base: None,
        }];
        let func = &mut program.funcs[0];
        func.values = values;
        func.blocks = vec![
            Block {
                params: Vec::new(),
                ops: vec![ValueId(0), ValueId(1), ValueId(2), ValueId(3)],
                terminator: Terminator::Jump {
                    target: crate::hir::BlockId(1),
                    args: vec![ValueId(2)],
                },
            },
            Block {
                params: vec![ValueId(4)],
                ops: Vec::new(),
                terminator: Terminator::Jump {
                    target: crate::hir::BlockId(2),
                    args: vec![ValueId(4)],
                },
            },
            Block {
                params: vec![ValueId(5)],
                ops: vec![ValueId(6)],
                terminator: Terminator::Return(Some(ValueId(6))),
            },
        ];
        insert(&mut program).expect("complete RC analysis");
        let func = &program.funcs[0];
        let gives_back_the_cell = |value: &ValueId| {
            matches!(
                func.values[value.0 as usize].kind,
                OpKind::FieldGet {
                    object: ValueId(2),
                    ..
                }
            )
        };
        let ops = &func.blocks[2].ops;
        let read = ops.iter().position(|value| *value == ValueId(6));
        let released: Vec<usize> = ops
            .iter()
            .enumerate()
            .filter(|(_, value)| gives_back_the_cell(value))
            .map(|(at, _)| at)
            .collect();
        assert!(
            !released.is_empty() && read.is_some_and(|read| released.iter().all(|at| *at > read)),
            "the cell's string is given back before `read` reads it: {:?}",
            ops.iter()
                .map(|value| &func.values[value.0 as usize].kind)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "the two-block lifetime fixture and its release checks belong together"
    )]
    fn a_frame_object_stored_in_an_array_survives_a_read_in_another_block() {
        let cell = HirType::Managed(ManagedType::Object(nts_semantic_schema::TypeId(1)));
        let array = HirType::Managed(ManagedType::Array(Box::new(cell.clone())));
        let mut program = straight(op(OpKind::Param(0), number()), Vec::new());
        program.layouts = vec![Layout {
            types: vec![nts_semantic_schema::TypeId(1)],
            name: "Cell".to_owned(),
            interfaces: Vec::new(),
            fields: vec![crate::hir::Field {
                name: "value".to_owned().into(),
                ty: string(),
                readonly: false,
                declared_by: None,
                written: None,
            }],
            methods: std::collections::BTreeMap::new(),
            base: None,
        }];
        let func = &mut program.funcs[0];
        func.values = vec![
            op(OpKind::Param(0), number()),
            call("nts_number_to_string", vec![ValueId(0)], string()),
            op(
                OpKind::ObjectNew {
                    frame: true,
                    region: None,
                },
                cell.clone(),
            ),
            op(
                OpKind::FieldSet {
                    object: ValueId(2),
                    field: 0,
                    value: ValueId(1),
                },
                HirType::Void,
            ),
            op(
                OpKind::ArrayNew {
                    length: ValueId(0),
                    fill: ArrayFill::Holes,
                    region: None,
                },
                array,
            ),
            op(
                OpKind::ArraySet {
                    array: ValueId(4),
                    index: ValueId(0),
                    value: ValueId(2),
                    checked: false,
                },
                HirType::Void,
            ),
            op(
                OpKind::ArrayGet {
                    array: ValueId(4),
                    index: ValueId(0),
                    checked: false,
                },
                cell,
            ),
            call("read", vec![ValueId(6)], number()),
        ];
        func.blocks = vec![
            Block {
                params: Vec::new(),
                ops: (0..6).map(ValueId).collect(),
                terminator: Terminator::Jump {
                    target: BlockId(1),
                    args: Vec::new(),
                },
            },
            Block {
                params: Vec::new(),
                ops: vec![ValueId(6), ValueId(7)],
                terminator: Terminator::Return(Some(ValueId(7))),
            },
        ];
        insert(&mut program).expect("complete RC analysis");
        let func = &program.funcs[0];
        let gives_back_the_cell = |value: &ValueId| {
            matches!(
                func.values[value.0 as usize].kind,
                OpKind::FieldGet {
                    object: ValueId(2),
                    ..
                }
            )
        };
        assert!(
            !func.blocks[0].ops.iter().any(gives_back_the_cell),
            "the array still reaches the cell on the next block"
        );
        let read = func.blocks[1]
            .ops
            .iter()
            .position(|value| *value == ValueId(7));
        let releases: Vec<_> = func.blocks[1]
            .ops
            .iter()
            .enumerate()
            .filter(|(_, value)| gives_back_the_cell(value))
            .map(|(at, _)| at)
            .collect();
        assert!(
            !releases.is_empty() && read.is_some_and(|read| releases.iter().all(|at| *at > read)),
            "the cell must give its field back after the array read"
        );
    }

    /// Where each release landed, as the index among the block's operations
    /// of the original value it follows.
    fn released_after(program: &Program) -> Vec<(ValueId, Option<ValueId>)> {
        let func = &program.funcs[0];
        let mut last = None;
        let mut found = Vec::new();
        for value in &func.blocks[0].ops {
            match func.values[value.0 as usize].kind {
                OpKind::Release(released) => found.push((released, last)),
                OpKind::Retain(_) => {}
                _ => last = Some(*value),
            }
        }
        found
    }

    /// A temporary is given back after the operation that last reads it, not
    /// when the function returns: `later` runs without it.
    #[test]
    fn a_temporary_is_released_after_its_last_use() {
        let mut program = straight(call("use", vec![ValueId(1)], number()), Vec::new());
        insert(&mut program).expect("complete RC analysis");
        assert_eq!(
            released_after(&program),
            vec![(ValueId(1), Some(ValueId(2)))]
        );
    }

    /// A pointer into it holds no count -- `char *` of a string handed to C
    /// -- so the string lives as long as the pointer is read: past `later`,
    /// which reads the pointer.
    #[test]
    fn a_pointer_into_a_value_keeps_it() {
        let pointer = HirType::NativePointer(crate::hir::native::Pointee::Scalar(
            crate::hir::native::Scalar::Char,
        ));
        let mut program = straight(op(OpKind::Convert(ValueId(1)), pointer), vec![ValueId(2)]);
        insert(&mut program).expect("complete RC analysis");
        assert_eq!(
            released_after(&program),
            vec![(ValueId(1), Some(ValueId(3)))]
        );
    }

    /// The raw address a view lends C -- `nts_view_bytes`, a pointer into the
    /// view's own storage -- holds no count and is read by `later`, so the
    /// view is released after `later` and not after the lend. Released after
    /// the lend, `later` reads freed memory: a use-after-free, and the one
    /// failure in this placement that is not a wrong number.
    #[test]
    fn a_raw_address_into_a_managed_value_keeps_it() {
        let bytes = HirType::NativePointer(crate::hir::native::Pointee::Scalar(
            crate::hir::native::Scalar::UInt8,
        ));
        let mut program = straight(
            call("nts_view_bytes", vec![ValueId(1)], bytes),
            vec![ValueId(2)],
        );
        insert(&mut program).expect("complete RC analysis");
        assert_eq!(
            released_after(&program),
            vec![(ValueId(1), Some(ValueId(3)))]
        );
    }

    /// A counted foreign object keeps its block's end, past its last use:
    /// `parser.delegate = delegate; parser.parse()` hands the delegate to an
    /// `assign` property, which holds no count, and releasing the delegate at
    /// its last use deallocated it before `parse()` sent to it (macos-classes,
    /// 2026-09-25). Nothing here can see which properties are `assign`, so
    /// the exclusion is the protection, not a conservatism to remove.
    #[test]
    fn a_delegate_handed_to_an_assign_property_outlives_its_last_use() {
        let delegate = HirType::NativePointer(crate::hir::native::Pointee::Opaque(
            crate::hir::native::Handle {
                tag: "Elements".to_owned(),
                ancestors: vec!["NSObject".to_owned()],
                family: crate::hir::native::Family::Objc,
                interface: false,
                spelling: crate::hir::native::Spelling::Tag,
            },
        ));
        let values = vec![
            op(OpKind::Param(0), number()),                         // %0
            call("objc_make_delegate", vec![ValueId(0)], delegate), // %1  owned
            call("set_delegate", vec![ValueId(1)], HirType::Void),  // %2  its last use
            call("parse", Vec::new(), number()),                    // %3  sends to it
        ];
        let mut program = straight(op(OpKind::Param(0), number()), Vec::new());
        program.funcs[0].values = values;
        insert(&mut program).expect("complete RC analysis");
        let func = &program.funcs[0];
        let releases: Vec<usize> = func.blocks[0]
            .ops
            .iter()
            .enumerate()
            .filter(|(_, v)| matches!(func.values[v.0 as usize].kind, OpKind::Release(ValueId(1))))
            .map(|(at, _)| at)
            .collect();
        let parse = func.blocks[0].ops.iter().position(|v| *v == ValueId(3));
        assert!(
            releases.len() == 1 && parse.is_some_and(|parse| releases[0] > parse),
            "the delegate is released before `parse` sends to it: {:?}",
            func.blocks[0]
                .ops
                .iter()
                .map(|v| &func.values[v.0 as usize].kind)
                .collect::<Vec<_>>()
        );
    }

    /// A counted foreign handle made after an exit it never reaches is still
    /// held to the exits it does: `if (!ok) return 0; const panel = make();
    /// read(panel); return later()`. Every Windows Runtime call branches to a
    /// throwing exit, so asking the handle to dominate *every* exit left the
    /// rule a dead letter there, and `panel.children.size` released the panel
    /// between its two calls -- XAML cleared the destroyed panel's children and
    /// the size read 0 (winui-hello's `replaced`, under rc only).
    #[test]
    #[expect(clippy::too_many_lines, reason = "over 100 lines once formatted")]
    fn a_foreign_handle_made_after_an_early_exit_outlives_its_last_read() {
        let handle = objc_handle("Elements");
        let native = crate::hir::native::Type::Pointer(crate::hir::native::Pointee::Opaque(
            crate::hir::native::Handle {
                tag: "Elements".to_owned(),
                ancestors: vec!["NSObject".to_owned()],
                family: crate::hir::native::Family::Objc,
                interface: false,
                spelling: crate::hir::native::Spelling::Tag,
            },
        ));
        let read = crate::hir::native::Function {
            thunk: None,
            name: "read".to_owned(),
            convention: crate::hir::native::Convention::C,
            retention: vec![crate::hir::native::Retention::Unknown],
            roles: vec![crate::hir::native::Role::Plain],
            parameters: vec![native],
            result: crate::hir::native::Type::Void,
            variadic: None,
            declared_at: None,
            returns_string: None,
            returns_array: None,
            returns_dictionary: None,
            returns_set: None,
            send: None,
            returns_owned: false,
            consumes: Vec::new(),
            frameworks: Vec::new(),
            libraries: Vec::new(),
            defaults: Vec::new(),
            result_as: None,
            vtable: None,
            hresult: false,
            result_as_number: false,
        };
        let values = vec![
            op(OpKind::Param(0), number()),              // %0
            call("ok", Vec::new(), HirType::Bool),       // %1
            call("objc_make", vec![ValueId(0)], handle), // %2  owned
            op(
                OpKind::Call {
                    callee: Callee::Native(std::sync::Arc::new(read)),
                    args: vec![ValueId(2)],
                    frame: None,
                },
                HirType::Void,
            ), // %3  its last read
            call("later", Vec::new(), number()),         // %4
            call("failed", Vec::new(), HirType::Bool),   // %5
        ];
        let mut program = straight(op(OpKind::Param(0), number()), Vec::new());
        let func = &mut program.funcs[0];
        func.values = values;
        func.blocks = vec![
            Block {
                params: Vec::new(),
                ops: vec![ValueId(0), ValueId(1)],
                terminator: Terminator::Branch {
                    cond: ValueId(1),
                    then_target: crate::hir::BlockId(2),
                    then_args: Vec::new(),
                    else_target: crate::hir::BlockId(1),
                    else_args: Vec::new(),
                },
            },
            // The early exit, before the handle exists.
            Block {
                params: Vec::new(),
                ops: Vec::new(),
                terminator: Terminator::Return(Some(ValueId(0))),
            },
            // The read, then the check every Windows Runtime call ends in: a
            // failure throws (an exit of its own) and success goes on.
            Block {
                params: Vec::new(),
                ops: vec![ValueId(2), ValueId(3), ValueId(5)],
                terminator: Terminator::Branch {
                    cond: ValueId(5),
                    then_target: crate::hir::BlockId(3),
                    then_args: Vec::new(),
                    else_target: crate::hir::BlockId(4),
                    else_args: Vec::new(),
                },
            },
            Block {
                params: Vec::new(),
                ops: Vec::new(),
                terminator: Terminator::Unreachable,
            },
            Block {
                params: Vec::new(),
                ops: vec![ValueId(4)],
                terminator: Terminator::Return(Some(ValueId(4))),
            },
        ];
        insert(&mut program).expect("complete RC analysis");
        let func = &program.funcs[0];
        let ops = &func.blocks[4].ops;
        let releases: Vec<usize> = ops
            .iter()
            .enumerate()
            .filter(|(_, v)| matches!(func.values[v.0 as usize].kind, OpKind::Release(ValueId(2))))
            .map(|(at, _)| at)
            .collect();
        let later = ops.iter().position(|v| *v == ValueId(4));
        assert!(
            releases.len() == 1 && later.is_some_and(|later| releases[0] > later),
            "the handle is released before `later`: {:?}",
            ops.iter()
                .map(|v| &func.values[v.0 as usize].kind)
                .collect::<Vec<_>>()
        );
        assert!(
            func.blocks[1]
                .ops
                .iter()
                .all(|v| !matches!(func.values[v.0 as usize].kind, OpKind::Release(ValueId(2)))),
            "the early exit releases a handle it never saw"
        );
    }

    /// `f(n) { %1 = s(n); %2 = s(n); br ok(), b1, b2 } b1: { nts_uncaught(%2);
    /// <end> } b2: { return later(%1) }`, in a program whose uncaught
    /// exception ends the process. `%1` dies on the edge into `b1`; `%2` is
    /// what `b1`'s call reads. With `returns`, `b1` ends in `return` instead,
    /// so it does not end the process. With `handed`, the edge hands `%2` to
    /// `b1`'s parameter `%6`, which the terminal call reads: a value dying on
    /// the edge that the block still reads.
    fn into_an_exit(returns: bool, handed: bool) -> Program {
        let values = vec![
            op(OpKind::Param(0), number()),                           // %0
            call("nts_number_to_string", vec![ValueId(0)], string()), // %1
            call("nts_number_to_string", vec![ValueId(0)], string()), // %2
            call("ok", Vec::new(), HirType::Bool),                    // %3
            call(
                "nts_uncaught",
                vec![ValueId(if handed { 6 } else { 2 })],
                HirType::Void,
            ), // %4
            call("later", vec![ValueId(1)], number()),                // %5
            op(OpKind::BlockParam(0), string()),                      // %6
        ];
        let mut program = straight(op(OpKind::Param(0), number()), Vec::new());
        program.entry_unwind = Some(crate::hir::EntryUnwind::Terminal);
        let func = &mut program.funcs[0];
        func.values = values;
        func.blocks = vec![
            Block {
                params: Vec::new(),
                ops: vec![ValueId(0), ValueId(1), ValueId(2), ValueId(3)],
                terminator: Terminator::Branch {
                    cond: ValueId(3),
                    then_target: crate::hir::BlockId(1),
                    then_args: if handed { vec![ValueId(2)] } else { Vec::new() },
                    else_target: crate::hir::BlockId(2),
                    else_args: Vec::new(),
                },
            },
            Block {
                params: if handed { vec![ValueId(6)] } else { Vec::new() },
                ops: vec![ValueId(4)],
                terminator: if returns {
                    Terminator::Return(Some(ValueId(0)))
                } else {
                    Terminator::Unreachable
                },
            },
            Block {
                params: Vec::new(),
                ops: vec![ValueId(5)],
                terminator: Terminator::Return(Some(ValueId(5))),
            },
        ];
        insert(&mut program).expect("complete RC analysis");
        program
    }

    /// Where each of `%1` and `%2` is released, as the block each release
    /// leads into or sits in: `(value, block)`.
    fn releases_reaching(program: &Program) -> Vec<(u32, usize)> {
        let func = &program.funcs[0];
        let mut found = Vec::new();
        for (at, block) in func.blocks.iter().enumerate() {
            for id in &block.ops {
                if let OpKind::Release(value) = func.values[id.0 as usize].kind {
                    // An edge's own block lands in one successor; an original
                    // block is where its release runs.
                    let landing = match block.terminator {
                        Terminator::Jump { target, .. } if at >= 3 => target.0 as usize,
                        _ => at,
                    };
                    found.push((value.0, landing));
                }
            }
        }
        found.sort_unstable();
        found
    }

    /// An edge into a block that ends the process releases nothing: not `%1`,
    /// dead on that edge, and not `%2`, which the terminal call still reads
    /// and nothing gives back after it. The other edge still gives `%2` back.
    #[test]
    fn an_edge_into_a_terminal_exit_gives_nothing_back() {
        let program = into_an_exit(false, false);
        let releases = releases_reaching(&program);
        assert!(
            releases.iter().all(|(_, block)| *block != 1),
            "released on the way into the terminal exit: {releases:?}"
        );
        assert!(
            releases.contains(&(2, 2)),
            "%2 still dies on the other edge: {releases:?}"
        );
        assert!(
            releases.contains(&(1, 2)),
            "%1 still dies after `later`: {releases:?}"
        );
    }

    /// A value the edge hands to the terminal block, whose terminal call reads
    /// it: read before the end, and given back nowhere on the way, since
    /// nothing runs after the call.
    #[test]
    fn a_value_handed_into_a_terminal_exit_is_read_and_never_given_back() {
        let program = into_an_exit(false, true);
        let releases = releases_reaching(&program);
        assert!(
            releases
                .iter()
                .all(|(value, block)| *block != 1 && *value != 6),
            "released on the way into the terminal exit: {releases:?}"
        );
        let func = &program.funcs[0];
        assert!(
            func.blocks[1]
                .ops
                .iter()
                .any(|id| matches!(&func.values[id.0 as usize].kind, OpKind::Call { args, .. } if args == &vec![ValueId(6)])),
            "the terminal call still reads what it was handed"
        );
    }

    /// The control: the same exit returning, so the call goes on after it,
    /// gives `%1` back on the edge into it and `%2` after its read.
    #[test]
    fn an_edge_into_a_returning_exit_gives_back_what_dies_on_it() {
        let releases = releases_reaching(&into_an_exit(true, false));
        assert!(
            releases.contains(&(1, 1)),
            "%1 dies on the edge into the exit: {releases:?}"
        );
        assert!(
            releases.contains(&(2, 1)),
            "%2 dies in the exit: {releases:?}"
        );
    }

    /// A handle made before a loop whose body can throw is held *through* the
    /// loop, and released at the exits, never inside it: one `ValueId` is one
    /// object here, since it is defined once, so a release per iteration would
    /// be a release per iteration of one reference. `make(); while (more()) {
    /// if (failed()) throw; } return later()`.
    ///
    /// **A guard, not a witness.** This handle is defined in the entry block,
    /// so it dominated every exit and the old condition held it too; the test
    /// passes either way. What it stops is a future change releasing inside
    /// the loop. The witness that the new condition was needed is
    /// `a_foreign_handle_made_after_an_early_exit_outlives_its_last_read`, and
    /// winui-hello's `replaced` arm on the platform.
    #[test]
    fn a_foreign_handle_held_through_a_loop_is_released_at_its_exits_only() {
        let values = vec![
            op(OpKind::Param(0), number()),                               // %0
            call("objc_make", vec![ValueId(0)], objc_handle("Elements")), // %1  owned
            call("more", Vec::new(), HirType::Bool),                      // %2
            call("failed", Vec::new(), HirType::Bool),                    // %3
            call("later", Vec::new(), number()),                          // %4
        ];
        let mut program = straight(op(OpKind::Param(0), number()), Vec::new());
        let func = &mut program.funcs[0];
        func.values = values;
        let branch = |cond: u32, then_target: u32, else_target: u32| Terminator::Branch {
            cond: ValueId(cond),
            then_target: crate::hir::BlockId(then_target),
            then_args: Vec::new(),
            else_target: crate::hir::BlockId(else_target),
            else_args: Vec::new(),
        };
        func.blocks = vec![
            // b0: the handle, then the loop.
            Block {
                params: Vec::new(),
                ops: vec![ValueId(0), ValueId(1)],
                terminator: Terminator::Jump {
                    target: crate::hir::BlockId(1),
                    args: Vec::new(),
                },
            },
            // b1: the loop's head.
            Block {
                params: Vec::new(),
                ops: vec![ValueId(2)],
                terminator: branch(2, 2, 4),
            },
            // b2: its body, whose call can fail.
            Block {
                params: Vec::new(),
                ops: vec![ValueId(3)],
                terminator: branch(3, 3, 1),
            },
            // b3: the failure, an exit inside the loop's reach.
            Block {
                params: Vec::new(),
                ops: Vec::new(),
                terminator: Terminator::Unreachable,
            },
            // b4: after the loop.
            Block {
                params: Vec::new(),
                ops: vec![ValueId(4)],
                terminator: Terminator::Return(Some(ValueId(4))),
            },
        ];
        insert(&mut program).expect("complete RC analysis");
        let func = &program.funcs[0];
        let released_in = |block: usize| {
            func.blocks[block]
                .ops
                .iter()
                .filter(|v| matches!(func.values[v.0 as usize].kind, OpKind::Release(ValueId(1))))
                .count()
        };
        let ops = |block: usize| {
            func.blocks[block]
                .ops
                .iter()
                .map(|v| &func.values[v.0 as usize].kind)
                .collect::<Vec<_>>()
        };
        // The loop's blocks and any block an edge's release was split into
        // on the way round: none may release it.
        for (block, _) in func
            .blocks
            .iter()
            .enumerate()
            .filter(|(at, _)| ![3, 4].contains(at))
        {
            assert_eq!(
                released_in(block),
                0,
                "b{block} releases the handle inside or before the loop: {:?}",
                ops(block)
            );
        }
        assert_eq!(
            released_in(3),
            1,
            "the failure exit does not release it once: {:?}",
            ops(3)
        );
        assert_eq!(
            released_in(4),
            1,
            "the return does not release it once: {:?}",
            ops(4)
        );
        let later = func.blocks[4].ops.iter().position(|v| *v == ValueId(4));
        let release = func.blocks[4]
            .ops
            .iter()
            .position(|v| matches!(func.values[v.0 as usize].kind, OpKind::Release(ValueId(1))));
        assert!(later < release, "released before `later`: {:?}", ops(4));
    }

    /// An Objective-C handle, `Elements : NSObject`, or the `NSObject` view of
    /// one.
    fn objc_handle(tag: &str) -> HirType {
        HirType::NativePointer(crate::hir::native::Pointee::Opaque(
            crate::hir::native::Handle {
                tag: tag.to_owned(),
                ancestors: if tag == "NSObject" {
                    Vec::new()
                } else {
                    vec!["NSObject".to_owned()]
                },
                family: crate::hir::native::Family::Objc,
                interface: false,
                spelling: crate::hir::native::Spelling::Tag,
            },
        ))
    }

    #[test]
    fn every_native_use_beyond_64_sibling_views_is_examined() {
        let ty = objc_handle("NSObject");
        let mut program = straight(op(OpKind::Param(0), ty.clone()), Vec::new());
        let func = &mut program.funcs[0];
        func.values = vec![
            op(OpKind::Param(0), ty.clone()),
            op(
                OpKind::Erase {
                    value: ValueId(0),
                    absent: Absent::Impossible,
                    slots: Absent::Impossible,
                },
                HirType::Erased,
            ),
        ];
        for _ in 0..70 {
            func.values
                .push(op(OpKind::Convert(ValueId(0)), ty.clone()));
        }
        func.values.push(op(
            OpKind::Call {
                callee: Callee::Native(std::sync::Arc::new(crate::hir::native::Function {
                    thunk: None,
                    name: "platform_keeps_the_view".into(),
                    convention: crate::hir::native::Convention::C,
                    parameters: vec![crate::hir::native::Type::Pointer(
                        crate::hir::native::Pointee::Void,
                    )],
                    result: crate::hir::native::Type::Void,
                    retention: vec![crate::hir::native::Retention::Unknown],
                    roles: vec![crate::hir::native::Role::Plain],
                    variadic: None,
                    declared_at: None,
                    returns_string: None,
                    returns_array: None,
                    returns_dictionary: None,
                    returns_set: None,
                    send: None,
                    returns_owned: false,
                    consumes: Vec::new(),
                    frameworks: Vec::new(),
                    libraries: Vec::new(),
                    defaults: Vec::new(),
                    result_as: None,
                    vtable: None,
                    hresult: false,
                    result_as_number: false,
                })),
                args: vec![ValueId(2)],
                frame: None,
            },
            HirType::Void,
        ));
        func.blocks[0].ops = (0..func.values.len())
            .map(|at| ValueId(u32::try_from(at).expect("small graph")))
            .collect();
        func.blocks[0].terminator = Terminator::Return(None);
        assert!(
            !only_erased(func, ValueId(0)),
            "the pending early view reaches native code"
        );
        // One difference: the last use is a known runtime reader retaining none.
        let last = func.values.last_mut().expect("native use");
        if let OpKind::Call { callee, .. } = &mut last.kind {
            *callee = Callee::External("nts_gobject_made".into());
        }
        assert!(
            only_erased(func, ValueId(0)),
            "all consumers are accounted for"
        );
    }

    /// `f(n) { %1 = make(n); ...erase %1, through `views` Converts...; store(erased); later() }`,
    /// and where the release of %1 landed against `later`.
    fn erased_temporary(views: usize) -> (Vec<usize>, Option<usize>) {
        let mut values = vec![
            op(OpKind::Param(0), number()),                               // %0
            call("objc_make", vec![ValueId(0)], objc_handle("Elements")), // %1  owned
        ];
        for _ in 0..views {
            let from = ValueId(u32::try_from(values.len() - 1).unwrap_or(u32::MAX));
            values.push(op(OpKind::Convert(from), objc_handle("NSObject")));
        }
        let erasing = ValueId(u32::try_from(values.len() - 1).unwrap_or(u32::MAX));
        values.push(op(
            OpKind::Erase {
                value: erasing,
                absent: Absent::Impossible,
                slots: Absent::Impossible,
            },
            HirType::Erased,
        ));
        let erased = ValueId(u32::try_from(values.len() - 1).unwrap_or(u32::MAX));
        values.push(call("store", vec![erased], HirType::Void));
        values.push(call("later", Vec::new(), number()));
        let later = ValueId(u32::try_from(values.len() - 1).unwrap_or(u32::MAX));
        let mut program = straight(op(OpKind::Param(0), number()), Vec::new());
        program.funcs[0].blocks[0].ops = (0..values.len())
            .map(|at| ValueId(u32::try_from(at).unwrap_or(u32::MAX)))
            .collect();
        program.funcs[0].blocks[0].terminator = Terminator::Return(Some(later));
        program.funcs[0].values = values;
        insert(&mut program).expect("complete RC analysis");
        let func = &program.funcs[0];
        let ops = &func.blocks[0].ops;
        // The object, by either name: an erasure at its last use takes its
        // reference, and the erased value gives it back.
        let releases = ops
            .iter()
            .enumerate()
            .filter(|(_, v)| {
                matches!(func.values[v.0 as usize].kind, OpKind::Release(released) if released == ValueId(1) || released == erased)
            })
            .map(|(at, _)| at)
            .collect();
        (releases, ops.iter().position(|v| *v == later))
    }

    /// The other half of the delegate's rule: a foreign object whose only use
    /// is being erased goes where nts counts it -- `map.set(k, new NSObject())`
    /// -- so nothing on the platform's side holds it uncounted, and it is given
    /// back after its last use, as ARC gives back a temporary at the end of its
    /// statement. Held to the end instead, a map's entry deleted before `later`
    /// was not the last holder (tests/interop/gtk-values, `temporary`).
    #[test]
    fn a_foreign_object_only_erased_is_released_after_its_last_use() {
        let (releases, later) = erased_temporary(0);
        assert!(
            !releases.is_empty()
                && later.is_some_and(|later| releases.iter().all(|at| *at < later)),
            "{releases:?} against `later` at {later:?}"
        );
    }

    /// The same through a view: `new GtkButton()` is a `GtkWidget *` converted
    /// to the button, and it is the view that is erased.
    #[test]
    fn a_foreign_object_erased_through_a_view_is_released_after_its_last_use() {
        let (releases, later) = erased_temporary(1);
        assert!(
            !releases.is_empty()
                && later.is_some_and(|later| releases.iter().all(|at| *at < later)),
            "{releases:?} against `later` at {later:?}"
        );
    }

    /// What the block holds once counted, retains and releases included.
    fn counted_kinds(program: &Program) -> Vec<&OpKind> {
        let func = &program.funcs[0];
        func.blocks[0]
            .ops
            .iter()
            .map(|v| &func.values[v.0 as usize].kind)
            .collect()
    }

    fn erasure_of_the_string() -> Op {
        op(
            OpKind::Erase {
                value: ValueId(1),
                absent: Absent::Impossible,
                slots: Absent::Impossible,
            },
            HirType::Erased,
        )
    }

    /// An erasure of a value that dies at it takes that value's reference: no
    /// retain of the erased value, no release of the original, and the erased
    /// value given back after its own last use. Counted as a copy, it was a
    /// retain and a release on one object with nothing between, per element
    /// of every tuple of unlike references (`tests/memory/tuple-cycle`).
    #[test]
    fn an_erasure_of_a_dying_value_is_a_move() {
        let mut program = straight(erasure_of_the_string(), vec![ValueId(2)]);
        let report = insert(&mut program).expect("complete RC analysis");
        assert_eq!(
            released_after(&program),
            vec![(ValueId(2), Some(ValueId(3)))]
        );
        let kinds = counted_kinds(&program);
        assert!(
            !kinds.iter().any(|k| matches!(k, OpKind::Retain(_))),
            "{kinds:?}"
        );
        assert_eq!(report.moves, 1);
    }

    /// The original read after its erasure keeps its own reference, and the
    /// erased copy takes one of its own: the retain comes first, and each is
    /// released after its own last use.
    #[test]
    fn a_counted_copy_does_not_hold_the_original() {
        let mut program = straight(erasure_of_the_string(), vec![ValueId(2), ValueId(1)]);
        insert(&mut program).expect("complete RC analysis");
        let kinds = counted_kinds(&program);
        let retained = kinds
            .iter()
            .position(|k| matches!(k, OpKind::Retain(ValueId(2))));
        let released = kinds
            .iter()
            .position(|k| matches!(k, OpKind::Release(ValueId(1))));
        assert!(retained.is_some() && retained < released, "{kinds:?}");
    }

    #[test]
    fn a_store_cycle_keeps_a_root_until_the_last_borrow() {
        let node = HirType::Managed(ManagedType::Object(nts_semantic_schema::TypeId(1)));
        for closes_cycle in [false, true] {
            let mut program = straight(op(OpKind::ConstInt(0), number()), Vec::new());
            program.layouts = vec![Layout {
                types: vec![nts_semantic_schema::TypeId(1)],
                name: "Link".to_owned(),
                interfaces: Vec::new(),
                fields: vec![crate::hir::Field {
                    name: "next".to_owned().into(),
                    ty: node.clone(),
                    readonly: false,
                    declared_by: None,
                    written: None,
                }],
                methods: std::collections::BTreeMap::new(),
                base: None,
            }];
            let func = &mut program.funcs[0];
            func.values = vec![
                op(OpKind::Param(0), number()),
                op(
                    OpKind::ObjectNew {
                        frame: false,
                        region: None,
                    },
                    node.clone(),
                ),
                op(
                    OpKind::ObjectNew {
                        frame: false,
                        region: None,
                    },
                    node.clone(),
                ),
                op(
                    OpKind::ObjectNew {
                        frame: false,
                        region: None,
                    },
                    node.clone(),
                ),
                op(
                    OpKind::FieldSet {
                        object: ValueId(2),
                        field: 0,
                        value: ValueId(1),
                    },
                    HirType::Void,
                ),
                op(
                    OpKind::FieldSet {
                        object: ValueId(if closes_cycle { 1 } else { 3 }),
                        field: 0,
                        value: ValueId(2),
                    },
                    HirType::Void,
                ),
                // It writes no slot, so both stores may ask for a move.
                call("nts_array_includes_ref", vec![ValueId(1)], number()),
            ];
            func.blocks[0].ops = (0..7).map(ValueId).collect();
            func.blocks[0].terminator = Terminator::Return(Some(ValueId(6)));
            insert(&mut program).expect("complete RC analysis");
            let kinds = counted_kinds(&program);
            let retained = kinds
                .iter()
                .position(|kind| matches!(kind, OpKind::Retain(ValueId(2))));
            let released = kinds
                .iter()
                .position(|kind| matches!(kind, OpKind::Release(ValueId(2))));
            if closes_cycle {
                let called = kinds.iter().position(|kind| matches!(kind, OpKind::Call { callee: Callee::External(name), .. } if name == "nts_array_includes_ref"));
                assert!(
                    retained.is_some() && retained < called && called < released,
                    "{kinds:?}"
                );
            } else {
                assert!(retained.is_none(), "{kinds:?}");
            }
        }
    }

    #[test]
    fn a_store_move_budget_exhaustion_keeps_the_count() {
        let program = straight(op(OpKind::ConstInt(0), number()), Vec::new());
        let mut transfers = StoreMoves {
            into: rustc_hash::FxHashMap::default(),
            budget: 0,
            exhausted: false,
        };
        let mut moved = rustc_hash::FxHashSet::default();
        let mut report = Report::default();
        assert!(!transfers.take(
            &program.funcs[0],
            &[],
            &OpKind::FieldSet {
                object: ValueId(1),
                field: 0,
                value: ValueId(1)
            },
            ValueId(1),
            &mut moved,
            &mut report,
        ));
        assert_eq!(report.move_budget_exhaustions, 1);
        assert!(moved.is_empty());
    }
    fn foreign_slot_program() -> Program {
        let mut program = straight(op(OpKind::Param(0), number()), Vec::new());
        let cell = HirType::Managed(ManagedType::Object(nts_semantic_schema::TypeId(1)));
        program.layouts = vec![Layout {
            types: vec![nts_semantic_schema::TypeId(1)],
            name: "ForeignCell".to_owned(),
            interfaces: Vec::new(),
            fields: vec![
                crate::hir::Field {
                    name: "next".to_owned().into(),
                    ty: string(),
                    readonly: false,
                    declared_by: None,
                    written: None,
                },
                crate::hir::Field {
                    name: "foreign".to_owned().into(),
                    ty: objc_handle("Element"),
                    readonly: false,
                    declared_by: None,
                    written: None,
                },
            ],
            methods: std::collections::BTreeMap::new(),
            base: None,
        }];
        program.funcs[0].params[0].ty = cell;
        program
    }

    #[test]
    fn copying_a_foreign_field_cannot_preserve_another_fields_null_fact() {
        copied_field_null_fact(true);
    }

    #[test]
    fn copying_a_managed_field_preserves_another_fields_null_fact() {
        copied_field_null_fact(false);
    }

    fn copied_field_null_fact(foreign: bool) {
        let mut program = foreign_slot_program();
        let held_type = if foreign {
            objc_handle("Element")
        } else {
            string()
        };
        program.layouts[0].fields[1].ty = held_type.clone();
        let func = &mut program.funcs[0];
        func.return_type = HirType::Void;
        func.values = vec![
            op(OpKind::Param(0), func.params[0].ty.clone()),
            op(OpKind::ConstNull, string()),
            op(
                OpKind::FieldSet {
                    object: ValueId(0),
                    field: 0,
                    value: ValueId(1),
                },
                HirType::Void,
            ),
            op(
                OpKind::FieldGet {
                    object: ValueId(0),
                    field: 1,
                },
                held_type,
            ),
            op(OpKind::ConstString("replacement".into()), string()),
            op(
                OpKind::FieldSet {
                    object: ValueId(0),
                    field: 0,
                    value: ValueId(4),
                },
                HirType::Void,
            ),
            call("clobber", vec![ValueId(0)], HirType::Void),
            call("read_native", vec![ValueId(3)], HirType::Void),
        ];
        func.blocks = vec![Block {
            params: Vec::new(),
            ops: (0..8).map(ValueId).collect(),
            terminator: Terminator::Return(None),
        }];
        insert(&mut program).expect("complete RC analysis");
        let func = &program.funcs[0];
        let ops = &func.blocks[0].ops;
        let at = |id| {
            ops.iter()
                .position(|value| *value == ValueId(id))
                .expect("the source operation remains after RC insertion")
        };
        assert!(
            ops[at(3) + 1..at(5)]
                .iter()
                .any(|id| matches!(func.value(*id).kind, OpKind::Retain(ValueId(3)))),
            "the foreign field is actually copied before the second store"
        );
        assert_eq!(
            ops[at(2) + 1..at(5)].iter().any(|id| matches!(
                func.value(*id).kind,
                OpKind::FieldGet {
                    object: ValueId(0),
                    field: 0
                }
            )),
            foreign,
            "field 0 must load and release its old value after the native retain can re-enter"
        );
    }

    #[test]
    fn a_native_exit_release_cannot_publish_a_returned_null_field_promise() {
        exit_cleanup_null_fact(true);
    }

    #[test]
    fn a_managed_exit_release_preserves_a_returned_null_field_promise() {
        exit_cleanup_null_fact(false);
    }

    fn exit_cleanup_null_fact(foreign: bool) {
        let mut program = foreign_slot_program();
        let held_type = if foreign {
            objc_handle("Element")
        } else {
            string()
        };
        // The managed twin holds no handle anywhere: a cell that held one
        // could free it when released, which re-enters as well.
        program.layouts[0].fields[1].ty = held_type.clone();
        let func = &mut program.funcs[0];
        let cell = func.params[0].ty.clone();
        func.name = "clear".into();
        func.return_type = cell.clone();
        func.values = vec![
            op(OpKind::Param(0), cell.clone()),
            call("make", Vec::new(), held_type),
            op(OpKind::ConstNull, string()),
            op(
                OpKind::FieldSet {
                    object: ValueId(0),
                    field: 0,
                    value: ValueId(2),
                },
                HirType::Void,
            ),
        ];
        func.blocks = vec![Block {
            params: Vec::new(),
            ops: (0..4).map(ValueId).collect(),
            terminator: Terminator::Return(Some(ValueId(0))),
        }];
        let mut caller = func.clone();
        caller.name = "refill".into();
        caller.return_type = HirType::Void;
        caller.values = vec![
            op(OpKind::Param(0), cell.clone()),
            op(OpKind::ConstString("replacement".into()), string()),
            op(
                OpKind::Call {
                    callee: Callee::Direct("clear".into()),
                    args: vec![ValueId(0)],
                    frame: None,
                },
                cell,
            ),
            op(
                OpKind::FieldSet {
                    object: ValueId(2),
                    field: 0,
                    value: ValueId(1),
                },
                HirType::Void,
            ),
        ];
        caller.blocks[0].terminator = Terminator::Return(None);
        program.funcs.push(caller);
        insert(&mut program).expect("complete RC analysis");
        let clear = &program.funcs[0];
        let ops = &clear.blocks[0].ops;
        let store = ops
            .iter()
            .position(|id| *id == ValueId(3))
            .expect("clear's null store remains after RC insertion");
        assert!(
            ops[if foreign { store + 1 } else { 0 }..]
                .iter()
                .any(|id| matches!(clear.value(*id).kind, OpKind::Release(ValueId(1)))),
            "the native local is actually released after the last null store"
        );
        let refill = &program.funcs[1];
        assert_eq!(
            refill.blocks[0].ops.iter().any(|id| matches!(
                refill.value(*id).kind,
                OpKind::FieldGet {
                    object: ValueId(2),
                    field: 0
                }
            )),
            foreign,
            "refill must keep its old-value release after clear's native exit cleanup can re-enter"
        );
    }

    /// `Cell { next: string, holder: Holder }` beside `Holder { h }`, where
    /// `h` is a foreign handle or, for the managed-only twin, a string; `s` is a
    /// string a borrowed load can read out of the holder. Freeing
    /// a `Holder` gives up `h`, and a foreign release can enter program code
    /// that writes `next`.
    fn managed_holder_program(foreign: bool) -> Program {
        let mut program = foreign_slot_program();
        let holder = HirType::Managed(ManagedType::Object(nts_semantic_schema::TypeId(2)));
        program.layouts[0].fields[1].ty = holder;
        program.layouts.push(Layout {
            types: vec![nts_semantic_schema::TypeId(2)],
            name: "Holder".to_owned(),
            interfaces: Vec::new(),
            fields: vec![
                crate::hir::Field {
                    name: "h".to_owned().into(),
                    ty: if foreign {
                        objc_handle("Element")
                    } else {
                        string()
                    },
                    readonly: false,
                    declared_by: None,
                    written: None,
                },
                crate::hir::Field {
                    name: "n".to_owned().into(),
                    ty: number(),
                    readonly: false,
                    declared_by: None,
                    written: None,
                },
                crate::hir::Field {
                    name: "s".to_owned().into(),
                    ty: string(),
                    readonly: false,
                    declared_by: None,
                    written: None,
                },
            ],
            methods: std::collections::BTreeMap::new(),
            base: None,
        });
        program
    }

    /// Whether the store `id` still loads its old `next` to release it,
    /// after the operation `after`.
    fn loads_next_between(func: &crate::hir::Func, after: u32, id: u32) -> bool {
        let ops = &func.blocks[0].ops;
        let at = |id| {
            ops.iter()
                .position(|value| *value == ValueId(id))
                .expect("the operation remains after RC insertion")
        };
        ops[at(after) + 1..at(id)].iter().any(|value| {
            matches!(
                func.value(*value).kind,
                OpKind::FieldGet {
                    object: ValueId(0),
                    field: 0
                }
            )
        })
    }

    #[test]
    fn releasing_an_old_object_that_holds_a_handle_ends_a_null_field_fact() {
        old_holder_null_fact(true);
    }

    #[test]
    fn releasing_an_old_managed_only_object_keeps_a_null_field_fact() {
        old_holder_null_fact(false);
    }

    /// `o.next = null; o.holder = null; o.next = "replacement"`: the second
    /// store releases the old holder, whose handle's release can write
    /// `o.next`, so the third store must not be an initializing one.
    fn old_holder_null_fact(foreign: bool) {
        let mut program = managed_holder_program(foreign);
        let holder = program.layouts[0].fields[1].ty.clone();
        let func = &mut program.funcs[0];
        func.return_type = HirType::Void;
        func.values = vec![
            op(OpKind::Param(0), func.params[0].ty.clone()),
            op(OpKind::ConstNull, string()),
            op(
                OpKind::FieldSet {
                    object: ValueId(0),
                    field: 0,
                    value: ValueId(1),
                },
                HirType::Void,
            ),
            op(OpKind::ConstNull, holder),
            op(
                OpKind::FieldSet {
                    object: ValueId(0),
                    field: 1,
                    value: ValueId(3),
                },
                HirType::Void,
            ),
            op(OpKind::ConstString("replacement".into()), string()),
            op(
                OpKind::FieldSet {
                    object: ValueId(0),
                    field: 0,
                    value: ValueId(5),
                },
                HirType::Void,
            ),
        ];
        func.blocks = vec![Block {
            params: Vec::new(),
            ops: (0..7).map(ValueId).collect(),
            terminator: Terminator::Return(None),
        }];
        insert(&mut program).expect("complete RC analysis");
        let func = &program.funcs[0];
        assert!(
            func.blocks[0].ops.iter().any(|value| matches!(
                func.value(*value).kind,
                OpKind::FieldGet {
                    object: ValueId(0),
                    field: 1
                }
            )),
            "the second store actually releases the old holder"
        );
        assert_eq!(
            loads_next_between(func, 2, 6),
            foreign,
            "the third store must load and release `next` after a holder's release can re-enter"
        );
    }

    #[test]
    fn a_last_use_release_of_an_object_that_holds_a_handle_ends_a_null_field_fact() {
        last_use_holder_null_fact(true);
    }

    #[test]
    fn a_last_use_release_of_a_managed_only_object_keeps_a_null_field_fact() {
        last_use_holder_null_fact(false);
    }

    /// `h = make(); o.next = null; h.n; o.next = "replacement"`: `h` is
    /// released after its last use, between the two stores. Its last use
    /// reads a number, so only `h`'s own release can reach the handle.
    fn last_use_holder_null_fact(foreign: bool) {
        let mut program = managed_holder_program(foreign);
        let holder = program.layouts[0].fields[1].ty.clone();
        let func = &mut program.funcs[0];
        func.return_type = HirType::Void;
        func.values = vec![
            op(OpKind::Param(0), func.params[0].ty.clone()),
            call("make", Vec::new(), holder),
            op(OpKind::ConstNull, string()),
            op(
                OpKind::FieldSet {
                    object: ValueId(0),
                    field: 0,
                    value: ValueId(2),
                },
                HirType::Void,
            ),
            op(
                OpKind::FieldGet {
                    object: ValueId(1),
                    field: 1,
                },
                number(),
            ),
            op(OpKind::ConstString("replacement".into()), string()),
            op(
                OpKind::FieldSet {
                    object: ValueId(0),
                    field: 0,
                    value: ValueId(5),
                },
                HirType::Void,
            ),
        ];
        func.blocks = vec![Block {
            params: Vec::new(),
            ops: (0..7).map(ValueId).collect(),
            terminator: Terminator::Return(None),
        }];
        insert(&mut program).expect("complete RC analysis");
        let func = &program.funcs[0];
        let ops = &func.blocks[0].ops;
        let store = ops
            .iter()
            .position(|value| *value == ValueId(6))
            .expect("the third store remains");
        assert!(
            ops[..store]
                .iter()
                .any(|value| matches!(func.value(*value).kind, OpKind::Release(ValueId(1)))),
            "the holder is actually released before the second `next` store: {:?}",
            ops.iter()
                .map(|value| &func.value(*value).kind)
                .collect::<Vec<_>>()
        );
        assert_eq!(
            loads_next_between(func, 3, 6),
            foreign,
            "the store must load and release `next` after the holder's last-use release can re-enter"
        );
    }

    #[test]
    fn a_release_after_a_leaning_read_of_an_object_that_holds_a_handle_ends_a_null_field_fact() {
        leaning_holder_null_fact(true);
    }

    #[test]
    fn a_release_after_a_leaning_read_of_a_managed_only_object_keeps_a_null_field_fact() {
        leaning_holder_null_fact(false);
    }

    /// `h = make(); x = h.s; o.next = null; x.length; o.next = "replacement"`:
    /// `x` is a borrowed load, so it leans on `h`, and `h` is released after
    /// `x.length` -- after the null store, though `h` itself is last read
    /// before it. `x.length` reads a string and gives up nothing of its own.
    fn leaning_holder_null_fact(foreign: bool) {
        let mut program = managed_holder_program(foreign);
        let holder = program.layouts[0].fields[1].ty.clone();
        let func = &mut program.funcs[0];
        func.return_type = HirType::Void;
        func.values = vec![
            op(OpKind::Param(0), func.params[0].ty.clone()),
            call("make", Vec::new(), holder),
            op(
                OpKind::FieldGet {
                    object: ValueId(1),
                    field: 2,
                },
                string(),
            ),
            op(OpKind::ConstNull, string()),
            op(
                OpKind::FieldSet {
                    object: ValueId(0),
                    field: 0,
                    value: ValueId(3),
                },
                HirType::Void,
            ),
            op(OpKind::Length(ValueId(2)), number()),
            op(OpKind::ConstString("replacement".into()), string()),
            op(
                OpKind::FieldSet {
                    object: ValueId(0),
                    field: 0,
                    value: ValueId(6),
                },
                HirType::Void,
            ),
        ];
        func.blocks = vec![Block {
            params: Vec::new(),
            ops: (0..8).map(ValueId).collect(),
            terminator: Terminator::Return(None),
        }];
        insert(&mut program).expect("complete RC analysis");
        let func = &program.funcs[0];
        let ops = &func.blocks[0].ops;
        let at = |id| {
            ops.iter()
                .position(|value| *value == ValueId(id))
                .expect("the operation remains after RC insertion")
        };
        assert!(
            ops[at(5)..at(7)]
                .iter()
                .any(|value| matches!(func.value(*value).kind, OpKind::Release(ValueId(1)))),
            "the holder is released after the leaning read, between the two stores: {:?}",
            ops.iter()
                .map(|value| &func.value(*value).kind)
                .collect::<Vec<_>>()
        );
        assert_eq!(
            loads_next_between(func, 4, 7),
            foreign,
            "the store must load and release `next` after a release that follows a leaning read can re-enter"
        );
    }

    #[test]
    fn a_release_at_a_retain_before_a_store_of_an_object_that_holds_a_handle_ends_a_null_field_fact()
     {
        retained_holder_null_fact(true);
    }

    #[test]
    fn a_release_at_a_retain_before_a_store_of_a_managed_only_object_keeps_a_null_field_fact() {
        retained_holder_null_fact(false);
    }

    /// `h = make(); x = wrap(h); o.next = null; o.next = x; x.length`, with
    /// `x` read in the next block too: `x` holds a count of its own and
    /// outlives the store, so the store retains it, and that retain reads
    /// `x`'s definition. `h` is released after the retain -- before the store
    /// itself, after the null store, though `h` is last named before both, and
    /// though `x.length` after the store would lean on `h` had `x` been a
    /// borrow.
    fn retained_holder_null_fact(foreign: bool) {
        let mut program = managed_holder_program(foreign);
        let holder = program.layouts[0].fields[1].ty.clone();
        let func = &mut program.funcs[0];
        func.return_type = HirType::Void;
        func.values = vec![
            op(OpKind::Param(0), func.params[0].ty.clone()),
            call("make", Vec::new(), holder),
            call("wrap", vec![ValueId(1)], string()),
            op(OpKind::ConstNull, string()),
            op(
                OpKind::FieldSet {
                    object: ValueId(0),
                    field: 0,
                    value: ValueId(3),
                },
                HirType::Void,
            ),
            op(
                OpKind::FieldSet {
                    object: ValueId(0),
                    field: 0,
                    value: ValueId(2),
                },
                HirType::Void,
            ),
            op(OpKind::Length(ValueId(2)), number()),
            op(OpKind::Length(ValueId(2)), number()),
        ];
        func.blocks = vec![
            Block {
                params: Vec::new(),
                ops: (0..7).map(ValueId).collect(),
                terminator: Terminator::Jump {
                    target: BlockId(1),
                    args: Vec::new(),
                },
            },
            Block {
                params: Vec::new(),
                ops: vec![ValueId(7)],
                terminator: Terminator::Return(None),
            },
        ];
        insert(&mut program).expect("complete RC analysis");
        let func = &program.funcs[0];
        let ops = &func.blocks[0].ops;
        let at = |id| {
            ops.iter()
                .position(|value| *value == ValueId(id))
                .expect("the operation remains after RC insertion")
        };
        assert!(
            ops[at(4)..at(5)]
                .iter()
                .any(|value| matches!(func.value(*value).kind, OpKind::Release(ValueId(1)))),
            "the holder is released after the retain, before the second store: {:?}",
            ops.iter()
                .map(|value| &func.value(*value).kind)
                .collect::<Vec<_>>()
        );
        assert_eq!(
            loads_next_between(func, 4, 5),
            foreign,
            "the store must load and release `next` after a release at its own retain can re-enter"
        );
    }
}
