//! A string a call builds only to be appended is built where it is appended.
//!
//! `object += member(key, quoted, "")` had `member` build
//! `quoteJSONString(key) + ":" + quoted` as a string of its own, hand it back,
//! and the caller copy it onto `object`: every character of every member written twice, and the
//! member's string allocated, filled and released only to be copied. That is
//! the inner loop of `benchmarks/cases/json-serialize`, and the same shape
//! nests four deep in `json-stringify-typed` (document, row, tags, meta).
//!
//! The answer is a second body for such a function, its **variant**, which
//! takes the caller's string as one more parameter and appends onto it what
//! the original would have returned: `member#into(key, quoted, gap, object)`.
//! Which calls are only appended and how each function builds what it returns
//! are core facts ([`super::appended_results`]); this pass acts on them.
//!
//! - Each return that reads an accumulation appends there instead: the
//!   accumulation's seed -- a literal, or a direct call's answer -- becomes
//!   the seed appended onto the caller's string (the seed call's own variant,
//!   where it has one), and every concatenation onto a member is unchanged.
//! - A return of a call's answer becomes a call of that callee's variant, or
//!   the answer appended where the callee has none; any other return is
//!   appended as it is.
//! - Each call whose answer is only appended -- `lhs + f(args)` -- becomes
//!   `f#into(args, lhs)`, at the call's own position, so nothing it evaluates
//!   moves past anything else.
//! - Each runtime helper's answer only appended -- `lhs + String(n)`,
//!   `lhs + s[i]`, `lhs + s.charAt(i)`, `lhs + String.fromCharCode(c)`,
//!   `lhs + s.slice(a, b)` -- becomes the helper that appends it without
//!   making it (`nts_str_append_number` and its siblings), where the call
//!   stands. In a variant too, so `numberText#into` writes the number into
//!   its caller's string.
//!
//! # Under counting only
//!
//! What pays is the reference the caller hands over and the in-place append
//! that follows: the variant takes its last parameter over, by the general
//! rule in [`super::own`] (a string read only as the left side of one
//! concatenation, or handed to a slot its callee takes over, once on every
//! path), so the caller moves its string in where it dies, and `rc` turns the
//! variant's first concatenation into `nts_str_append`, which writes in place
//! when the count says nobody else can see it. A caller that still reads its
//! string, a string a module binding or a closure also holds, a handler that
//! will read it if the callee throws: each keeps a reference, the count is
//! not one, and the append copies, as the concatenation did.
//!
//! A variant whose last parameter that rule does not take over would copy the
//! whole of the caller's string at its first append, every call -- quadratic
//! where the original was linear -- so a variant is kept only once
//! [`super::own::summarize`] says it takes the string over, and the calls into
//! it are rewritten only then.

use std::collections::{BTreeMap, BTreeSet};

use rustc_hash::{FxHashMap, FxHashSet};

use super::appended_results::{
    ReturnedString, appended_calls, appended_runtime_calls, returned_strings,
};
use super::{
    BinOp, Block, BlockId, Callee, Func, HirType, ManagedType, Memory, Op, OpKind, Param,
    ParamShape, Program, Terminator, ValueId, reachable::Roots,
};

const STRING: HirType = HirType::Managed(ManagedType::String);

/// Reserve the consuming variants of original builders, then fold fresh native
/// chains before routing the remaining appends. A finite chain can otherwise
/// disappear into its last operand's destination variant, leaving a temporary
/// prefix the exact copy no longer sees.
///
/// Answers the names of the variants it built.
pub(super) fn pass(
    program: &mut Program,
    provider: Memory,
    roots: Roots<'_>,
    backend: super::backend::Backend,
    foreign_counts: bool,
) -> FxHashSet<String> {
    let exact = matches!(
        backend,
        super::backend::Backend::C | super::backend::Backend::Llvm
    );
    let limit = program.string_limit;
    if provider != Memory::ReferenceCounting {
        if exact {
            for func in &mut program.funcs {
                super::concat::plan(func, super::concat::Storage::Native(None)).apply(func, limit);
            }
        } else if backend == super::backend::Backend::Jvm {
            fold_jvm_chains(program);
        }
        return FxHashSet::default();
    }
    let answers: FxHashMap<String, BTreeMap<ValueId, ReturnedString>> = program
        .funcs
        .iter()
        .filter(|func| !func.abstract_declaration && !func.blocks.is_empty())
        .filter_map(|func| Some((func.name.clone(), returned_strings(func)?)))
        .collect();
    let mut wanted = wanted(program, &answers);
    let names = variant_names(program, &wanted);
    let pristine_size = (program.funcs.len(), names.len());
    // A variant whose string the ownership rule does not take over is
    // dropped, which can leave another handing its string to one that no
    // longer exists; so build, ask, drop and build again until nothing drops.
    // Each round removes a function, so it ends.
    let folds = if exact {
        plan_original_folds(program, &answers, &wanted)
    } else {
        Vec::new()
    };
    loop {
        let mut trial = program.clone();
        for name in &wanted {
            let Some(func) = trial.funcs.iter().find(|func| func.name == *name) else {
                continue;
            };
            let variant = variant(func, &answers[name], &wanted, &names);
            debug_assert!(
                !variant
                    .values
                    .iter()
                    .any(|op| matches!(op.kind, OpKind::ConcatParts(_))),
                "destination variant {} must be built from pristine HIR",
                variant.name
            );
            trial.funcs.push(variant);
        }
        for (func, fold) in trial.funcs.iter_mut().zip(&folds) {
            fold.apply(func, limit);
        }
        // The runtime helpers' appends, in the variants as everywhere else: a
        // variant's first append may become one, and whether it takes its
        // string over is asked of what it will be.
        for func in &mut trial.funcs {
            send_helper_appends(func);
        }
        if wanted.is_empty() {
            debug_assert_eq!((program.funcs.len(), names.len()), pristine_size);
            *program = trial;
            return FxHashSet::default();
        }
        // The calls first, then the question: whether a variant takes its
        // string over is asked of its callers as well (`own`), and these are
        // they.
        for func in &mut trial.funcs {
            send_appends(func, &wanted, &names);
        }
        // A variant any original has stopped using can still name others.
        // Its calls cannot lend a parameter to a reachable variant. Prune
        // this trial before asking ownership and keep the pristine inputs.
        super::reachable::prune(&mut trial, roots);
        debug_assert_eq!((program.funcs.len(), names.len()), pristine_size);
        let summaries =
            super::own::summarize_with_foreign_counts(&trial, &trial.layouts, foreign_counts);
        let refused: Vec<String> = wanted
            .iter()
            .filter(|name| {
                let variant = &names[*name];
                let last = trial
                    .funcs
                    .iter()
                    .find(|func| func.name == *variant)
                    .map_or(0, |func| func.params.len().saturating_sub(1));
                !summaries.consumes(variant).is_some_and(|slots| {
                    u32::try_from(last).is_ok_and(|last| slots.contains(&last))
                })
            })
            .cloned()
            .collect();
        if refused.is_empty() {
            *program = trial;
            return wanted.iter().map(|name| names[name].clone()).collect();
        }
        for name in refused {
            wanted.remove(&name);
        }
    }
}

/// Compute the exact copies once from the original bodies before any trial
/// adds destination variants.
///
/// Only a function with a concatenation has a plan, and the program-wide facts
/// below (ownership's consumption, accumulations, builders) are read only by
/// one. A program with no concatenation computes none of them; a function
/// without one asks nothing of them.
fn plan_original_folds(
    program: &Program,
    answers: &FxHashMap<String, BTreeMap<ValueId, ReturnedString>>,
    wanted: &BTreeSet<String>,
) -> Vec<super::concat::Fold> {
    if !program.funcs.iter().any(super::concat::has_concatenation) {
        return std::iter::repeat_with(super::concat::Fold::default)
            .take(program.funcs.len())
            .collect();
    }
    let consumes = super::own::reference_consumption(program);
    let accumulations = super::concat::accumulations(program);
    let builders = returned_builders(program, answers, &accumulations);
    program
        .funcs
        .iter()
        .zip(&accumulations)
        .map(|(func, accumulation)| {
            if !super::concat::has_concatenation(func) {
                return super::concat::Fold::default();
            }
            let appends_into_builders = appended_calls(func)
                .into_iter()
                .filter(|&call| {
                    direct_callee(func, call)
                        .is_some_and(|callee| wanted.contains(callee) && builders.contains(callee))
                })
                .filter_map(|call| eligible_appending(func, call).map(|(_, append, _)| append))
                .collect();
            super::concat::plan(
                func,
                super::concat::Storage::Native(Some(super::concat::Reuse {
                    consumes: &consumes,
                    accumulation,
                    builders: appends_into_builders,
                })),
            )
        })
        .collect()
}

/// Materialize finite chains while preserving append storage on the JVM.
fn fold_jvm_chains(program: &mut Program) {
    use super::{concat, string_accumulators};
    if !program.funcs.iter().any(concat::has_concatenation) {
        return;
    }
    let chains = string_accumulators::chains::Plan::new(program);
    let slots = super::own::string_slot_appends(program);
    let folds: Vec<_> = program
        .funcs
        .iter()
        .map(|func| {
            if !concat::has_concatenation(func) {
                return concat::Fold::default();
            }
            let mut held = chains
                .values_in(func)
                .unwrap_or_else(|| string_accumulators::local(func));
            held.extend(slots.appends(func).iter().map(|one| one.append));
            concat::plan(func, concat::Storage::Jvm(held))
        })
        .collect();
    for (func, fold) in program.funcs.iter_mut().zip(folds) {
        fold.apply(func, program.string_limit);
    }
}

/// A forwarding function can promise to return a loop builder once every
/// return arm is a direct call to a known builder. A recursive cycle of
/// forwarding calls cannot establish that fact.
fn returned_builders(
    program: &Program,
    answers: &FxHashMap<String, BTreeMap<ValueId, ReturnedString>>,
    accumulations: &[super::concat::Accumulation],
) -> FxHashSet<String> {
    let mut builders: FxHashSet<_> = program
        .funcs
        .iter()
        .zip(accumulations)
        .filter(|(_, accumulation)| accumulation.returned)
        .map(|(func, _)| func.name.clone())
        .collect();
    loop {
        let before = builders.len();
        for func in &program.funcs {
            if answers.get(&func.name).is_some_and(|returns| {
                !returns.is_empty() && returns.values().all(|answer| {
                    matches!(answer, ReturnedString::Call(call) if direct_callee(func, *call).is_some_and(|callee| builders.contains(callee)))
                })
            }) {
                builders.insert(func.name.clone());
            }
        }
        if builders.len() == before {
            return builders;
        }
    }
}

/// The functions a variant may build onto its caller's string, by the
/// string limit's rule: those whose only effect a caller can see is the
/// string they answer, and whose only throw is a string-building operation's
/// refusal past the limit (`string_limit`).
///
/// A variant appends onto the caller's string, so its appends refuse where the
/// caller's string and its own together pass the limit, which can be before
/// the original's own string would. Node would finish the original and throw
/// at the caller's concatenation instead. Nothing tells the two apart when the
/// rest of the original can only build its answer or throw the same error:
/// no store, no call into code that could see or change the program's state,
/// and no other throw. A greatest fixpoint over direct calls, from the
/// compiler's own facts about each operation
/// ([`super::string_limit::unobservable`]): a function stays transparent until
/// it calls one that is not, so an unknown callee keeps the original and a
/// recursion that only builds strings is transparent. Recursion adds no
/// throw of its own here: its stack check stops the process
/// (`nts_stack_check_or_exit`) whichever string was being built.
fn refusal_transparent(program: &Program) -> FxHashSet<&str> {
    let names: FxHashMap<&str, usize> = program
        .funcs
        .iter()
        .enumerate()
        .map(|(index, func)| (func.name.as_str(), index))
        .collect();
    let mut blocked = vec![false; program.funcs.len()];
    let mut callers: Vec<Vec<usize>> = vec![Vec::new(); program.funcs.len()];
    for (index, func) in program.funcs.iter().enumerate() {
        if func.abstract_declaration || func.blocks.is_empty() {
            blocked[index] = true;
            continue;
        }
        let normal = reached_without_refusing(func);
        if !refusals_only_throw(func, &normal) {
            blocked[index] = true;
            continue;
        }
        for block in normal {
            for &value in &func.blocks[block].ops {
                let op = func.value(value);
                match &op.kind {
                    // A raising copy's raise leaves the flag set for the
                    // caller to test, and the variant built from this body
                    // would hand its caller a string with the flag still set.
                    OpKind::Call {
                        callee: Callee::Direct(name),
                        ..
                    } if name.ends_with(super::lower::RAISING_SUFFIX) => blocked[index] = true,
                    OpKind::Call {
                        callee: Callee::Direct(name),
                        ..
                    } => match names.get(name.as_str()) {
                        Some(&target) => callers[target].push(index),
                        None => blocked[index] = true,
                    },
                    _ => {
                        if !super::string_limit::unobservable(op) {
                            blocked[index] = true;
                        }
                    }
                }
            }
        }
    }
    let mut front: Vec<usize> = (0..program.funcs.len())
        .filter(|&index| blocked[index])
        .collect();
    while let Some(index) = front.pop() {
        for caller in std::mem::take(&mut callers[index]) {
            if !blocked[caller] {
                blocked[caller] = true;
                front.push(caller);
            }
        }
    }
    program
        .funcs
        .iter()
        .zip(&blocked)
        .filter(|(_, blocked)| !**blocked)
        .map(|(func, _)| func.name.as_str())
        .collect()
}

/// Whether every block only a refusal past the string limit reaches builds an
/// error and throws it out of `func`: a handler there would run its code at
/// the early refusal.
fn refusals_only_throw(func: &Func, normal: &[usize]) -> bool {
    let mut seen = vec![false; func.blocks.len()];
    for &at in normal {
        seen[at] = true;
    }
    func.blocks.iter().enumerate().all(|(at, block)| {
        seen[at]
            || block.ops.iter().all(|&value| {
                let op = func.value(value);
                match &op.kind {
                    OpKind::Call {
                        callee: Callee::External(name),
                        ..
                    } => matches!(name.as_str(), "nts_uncaught" | "nts_raise"),
                    OpKind::FieldSet { .. } => true,
                    _ => !super::dce::has_effects(op),
                }
            }) && match &block.terminator {
                Terminator::Unreachable | Terminator::Return(_) => true,
                Terminator::Jump { target, .. } => !seen[target.0 as usize],
                _ => false,
            }
    })
}

/// The blocks of `func` its entry reaches without taking the throwing edge of
/// a string-limit test: everything but the throws past the limit.
fn reached_without_refusing(func: &Func) -> Vec<usize> {
    let mut seen = vec![false; func.blocks.len()];
    let mut order = Vec::new();
    let mut front = vec![0usize];
    while let Some(at) = front.pop() {
        if at >= seen.len() || std::mem::replace(&mut seen[at], true) {
            continue;
        }
        order.push(at);
        let terminator = &func.blocks[at].terminator;
        if let Terminator::Branch {
            cond, else_target, ..
        } = terminator
            && super::string_limit::refused(func, func.value(*cond)).is_some()
        {
            front.push(else_target.0 as usize);
            continue;
        }
        front.extend(terminator.successors().iter().map(|next| next.0 as usize));
    }
    order
}

/// The functions worth a variant: those some only-appended call reaches, and
/// whose returns build into an accumulation, hand on to a function that does,
/// or answer a runtime helper that appends instead (`fused`) -- `return
/// nts_json_quote(value)`, which the variant's `into + ...` turns into the
/// helper's append -- through the variants that would call them in turn.
fn wanted(
    program: &Program,
    answers: &FxHashMap<String, BTreeMap<ValueId, ReturnedString>>,
) -> BTreeSet<String> {
    // Which would gain: an accumulation returned, or a call returned or
    // seeding one into a function that gains. A least fixpoint, so a cycle of
    // functions only handing on to each other gains nothing. Only a function
    // whose early refusal nobody can tell from node's late one
    // ([`refusal_transparent`]).
    let transparent = refusal_transparent(program);
    let mut gains: BTreeSet<String> = BTreeSet::new();
    loop {
        let before = gains.len();
        for (name, returns) in answers {
            let func = program.funcs.iter().find(|func| func.name == *name);
            let gain = returns.values().any(|answer| match answer {
                ReturnedString::Accumulated(_) => true,
                ReturnedString::Call(call) => func
                    .and_then(|func| direct_callee(func, *call))
                    .is_some_and(|callee| gains.contains(callee)),
                ReturnedString::Value(value) => {
                    func.is_some_and(|func| appends_instead(func, *value))
                }
            });
            if gain && transparent.contains(name.as_str()) {
                gains.insert(name.clone());
            }
        }
        if gains.len() == before {
            break;
        }
    }
    // Reached: from the calls only appended, then from what each variant calls.
    let mut reached: BTreeSet<String> = BTreeSet::new();
    let mut front: Vec<String> = program
        .funcs
        .iter()
        .flat_map(|func| {
            appended_calls(func)
                .into_iter()
                .filter_map(|call| direct_callee(func, call).map(str::to_owned))
                .collect::<Vec<_>>()
        })
        .collect();
    while let Some(name) = front.pop() {
        if !gains.contains(&name) || !reached.insert(name.clone()) {
            continue;
        }
        let Some(func) = program.funcs.iter().find(|func| func.name == name) else {
            continue;
        };
        for answer in answers[&name].values() {
            let calls: Vec<ValueId> = match answer {
                ReturnedString::Accumulated(members) => members.iter().copied().collect(),
                ReturnedString::Call(call) => vec![*call],
                ReturnedString::Value(_) => Vec::new(),
            };
            front.extend(
                calls
                    .into_iter()
                    .filter_map(|call| direct_callee(func, call).map(str::to_owned)),
            );
        }
    }
    reached
}

/// Whether `value` is a runtime helper's answer that a helper could append
/// instead (`fused`).
fn appends_instead(func: &Func, value: ValueId) -> bool {
    matches!(
        &func.values[value.0 as usize].kind,
        OpKind::Call { callee: Callee::External(helper), .. } if fused(helper).is_some()
    )
}

/// The callee of a direct call, if `value` is one.
fn direct_callee(func: &Func, value: ValueId) -> Option<&str> {
    match &func.values[value.0 as usize].kind {
        OpKind::Call {
            callee: Callee::Direct(name),
            ..
        } => Some(name),
        _ => None,
    }
}

/// A name for each variant that no function in the program has: `f#into`,
/// numbered past any it would collide with. `#` cannot appear in an
/// identifier, so only a method named `into` on a class `f` could take it,
/// and the numbering is for exactly that.
fn variant_names(program: &Program, wanted: &BTreeSet<String>) -> BTreeMap<String, String> {
    let mut taken: FxHashSet<String> = program.funcs.iter().map(|func| func.name.clone()).collect();
    wanted
        .iter()
        .map(|name| {
            let variant = super::unclaimed_name(&taken, format!("{name}#into"));
            taken.insert(variant.clone());
            (name.clone(), variant)
        })
        .collect()
}

/// `func`'s variant: one more parameter, the caller's string, onto which it
/// appends what `func` would have returned, and returns it.
fn variant(
    func: &Func,
    answers: &BTreeMap<ValueId, ReturnedString>,
    wanted: &BTreeSet<String>,
    names: &BTreeMap<String, String>,
) -> Func {
    let mut variant = func.clone();
    variant.name.clone_from(&names[&func.name]);
    // Internal by construction: only the calls rewritten below reach it.
    variant.exported = false;
    let slot = u32::try_from(variant.params.len()).unwrap_or(u32::MAX);
    variant.params.push(Param {
        name: "into".to_owned(),
        ty: STRING,
        origin: func.origin.clone(),
        shape: ParamShape::Ordinary,
        known: super::facts::Facts::TOP,
        written: None,
    });
    let into = push(&mut variant, OpKind::Param(slot), &func.origin);
    if let Some(entry) = variant.blocks.first_mut() {
        entry.ops.insert(0, into);
    }
    let refusing = refusing_block(&mut variant);
    let mut seeded: FxHashSet<ValueId> = FxHashSet::default();
    for (&returned, answer) in answers {
        match answer {
            ReturnedString::Accumulated(members) => {
                let live: BTreeSet<ValueId> = live_ops(&variant);
                for &member in members.iter().filter(|member| live.contains(member)) {
                    if !seeded.insert(member) {
                        continue;
                    }
                    match variant.values[member.0 as usize].kind.clone() {
                        OpKind::ConstString(_)
                        | OpKind::Call {
                            callee: Callee::External(_),
                            ..
                        } => append_after(&mut variant, member, into, refusing),
                        OpKind::Call {
                            callee: Callee::Direct(callee),
                            args,
                            frame,
                        } => {
                            if wanted.contains(&callee) {
                                let mut args = args;
                                args.push(into);
                                variant.values[member.0 as usize].kind = OpKind::Call {
                                    callee: Callee::Direct(names[&callee].clone()),
                                    args,
                                    frame,
                                };
                                test_refusal(&mut variant, member, refusing);
                            } else {
                                append_after(&mut variant, member, into, refusing);
                            }
                        }
                        _ => {}
                    }
                }
            }
            ReturnedString::Call(call) => {
                let OpKind::Call {
                    callee: Callee::Direct(callee),
                    args,
                    frame,
                } = variant.values[call.0 as usize].kind.clone()
                else {
                    continue;
                };
                if wanted.contains(&callee) {
                    let mut args = args;
                    args.push(into);
                    variant.values[call.0 as usize].kind = OpKind::Call {
                        callee: Callee::Direct(names[&callee].clone()),
                        args,
                        frame,
                    };
                } else {
                    append_at_returns(&mut variant, returned, into);
                }
            }
            ReturnedString::Value(_) => append_at_returns(&mut variant, returned, into),
        }
    }
    answer_refused_at_refusals(&mut variant, refusing);
    super::dce::prune_unreachable(&mut variant);
    variant
}

/// The block that answers the refused string: where every refusal in a
/// variant goes. The caller tests the variant's answer as it tested its
/// concatenation's (`string_limit`, [`send_appends`]), and throws there;
/// nothing the variant would have evaluated after the refusal can be seen
/// ([`refusal_transparent`]). So the variant keeps no throw of its own, and a
/// test whose refusal its appends carry to its answer goes as well
/// (`refusal_spans`): it is no larger than its appends.
fn refusing_block(func: &mut Func) -> BlockId {
    let answered = push(func, OpKind::RefusedString, &func.origin.clone());
    func.values[answered.0 as usize].ty = STRING;
    let refusing = BlockId(u32::try_from(func.blocks.len()).unwrap_or(u32::MAX));
    func.blocks.push(Block {
        params: Vec::new(),
        ops: vec![answered],
        terminator: Terminator::Return(Some(answered)),
    });
    refusing
}

/// Each refusal test the variant inherited, sent to `refusing` instead of its
/// throw; the throws are then unreachable.
fn answer_refused_at_refusals(func: &mut Func, refusing: BlockId) {
    for at in 0..func.blocks.len() {
        let Terminator::Branch { cond, .. } = func.blocks[at].terminator else {
            continue;
        };
        if super::string_limit::refused(func, func.value(cond)).is_none() {
            continue;
        }
        if let Terminator::Branch {
            then_target,
            then_args,
            ..
        } = &mut func.blocks[at].terminator
        {
            *then_target = refusing;
            then_args.clear();
        }
    }
}

/// Every value some block evaluates.
fn live_ops(func: &Func) -> BTreeSet<ValueId> {
    func.blocks
        .iter()
        .flat_map(|block| block.ops.iter().copied())
        .collect()
}

/// A new value in `func`, not yet in any block.
fn push(func: &mut Func, kind: OpKind, origin: &nts_semantic_schema::Origin) -> ValueId {
    let id = ValueId(u32::try_from(func.values.len()).unwrap_or(u32::MAX));
    let ty = match kind {
        OpKind::Param(_) | OpKind::Binary { .. } => STRING,
        _ => HirType::Void,
    };
    func.values.push(Op {
        kind,
        ty,
        origin: origin.clone(),
    });
    id
}

/// `into + seed` right after `seed`, standing for it everywhere it was read.
fn append_after(func: &mut Func, seed: ValueId, into: ValueId, refusing: BlockId) {
    let origin = func.values[seed.0 as usize].origin.clone();
    let appended = push(
        func,
        OpKind::Binary {
            op: BinOp::Concat,
            lhs: into,
            rhs: seed,
        },
        &origin,
    );
    let empty =
        matches!(&func.values[seed.0 as usize].kind, OpKind::ConstString(text) if text.is_empty());
    rename(func, seed, appended);
    // The substitution renamed the new value's own operand too.
    func.values[appended.0 as usize].kind = OpKind::Binary {
        op: BinOp::Concat,
        lhs: into,
        rhs: seed,
    };
    for block in &mut func.blocks {
        if let Some(at) = block.ops.iter().position(|op| *op == seed) {
            block.ops.insert(at + 1, appended);
            break;
        }
    }
    // Appending nothing cannot pass the limit. The append itself stays: the
    // caller's string is handed over on every path, and a path that handed
    // it back unchanged would not be taking it over.
    if !empty {
        test_refusal(func, appended, refusing);
    }
}

/// `to` read everywhere `from` was.
fn rename(func: &mut Func, from: ValueId, to: ValueId) {
    let of = |value: ValueId| if value == from { to } else { value };
    for block in &mut func.blocks {
        for &op in &block.ops {
            super::simplify::substitute(&mut func.values[op.0 as usize].kind, of);
        }
        super::simplify::substitute_terminator(&mut block.terminator, of);
    }
}

/// Past the string limit the append `appended` goes to `refusing`
/// ([`refusing_block`]).
fn test_refusal(func: &mut Func, appended: ValueId, refusing: BlockId) {
    let Some((at, position)) = func.blocks.iter().enumerate().find_map(|(at, block)| {
        block
            .ops
            .iter()
            .position(|op| *op == appended)
            .map(|position| (at, position))
    }) else {
        return;
    };
    let origin = func.values[appended.0 as usize].origin.clone();
    let none = push(func, OpKind::RefusedString, &origin);
    func.values[none.0 as usize].ty = STRING;
    let refused = push(
        func,
        OpKind::Binary {
            op: BinOp::Eq,
            lhs: appended,
            rhs: none,
        },
        &origin,
    );
    func.values[refused.0 as usize].ty = HirType::Bool;
    let rest = func.blocks[at].ops.split_off(position + 1);
    let terminator = std::mem::replace(&mut func.blocks[at].terminator, Terminator::Unreachable);
    let continued = BlockId(u32::try_from(func.blocks.len()).unwrap_or(u32::MAX));
    func.blocks.push(Block {
        params: Vec::new(),
        ops: rest,
        terminator,
    });
    func.blocks[at].ops.extend([none, refused]);
    func.blocks[at].terminator = Terminator::Branch {
        cond: refused,
        then_target: refusing,
        then_args: Vec::new(),
        else_target: continued,
        else_args: Vec::new(),
    };
}

/// `into + returned` before each return of `returned`, returned instead.
/// Past the string limit that answers the refused string, which the caller
/// tests.
fn append_at_returns(func: &mut Func, returned: ValueId, into: ValueId) {
    let origin = func.values[returned.0 as usize].origin.clone();
    for at in 0..func.blocks.len() {
        if func.blocks[at].terminator != Terminator::Return(Some(returned)) {
            continue;
        }
        let appended = push(
            func,
            OpKind::Binary {
                op: BinOp::Concat,
                lhs: into,
                rhs: returned,
            },
            &origin,
        );
        let block: &mut Block = &mut func.blocks[at];
        block.ops.push(appended);
        block.terminator = Terminator::Return(Some(appended));
    }
}

/// Send each call in `func` whose answer is only appended, to a function with
/// a variant, to that variant with the left side as its string: the call
/// becomes `f#into(args, lhs)` where it stands, and the concatenation goes.
fn send_appends(
    func: &mut Func,
    wanted: &BTreeSet<String>,
    names: &BTreeMap<String, String>,
) -> usize {
    let mut rewritten = 0;
    for call in appended_calls(func) {
        let Some(callee) = direct_callee(func, call).map(str::to_owned) else {
            continue;
        };
        let Some(variant) = names.get(&callee).filter(|_| wanted.contains(&callee)) else {
            continue;
        };
        if !callee.ends_with(super::lower::RAISING_SUFFIX) {
            rewritten += usize::from(send_one(func, call, variant));
            continue;
        }
        let mut trial = func.clone();
        if settle_raising_call(&mut trial, call) && send_one(&mut trial, call, variant) {
            super::dce::prune_unreachable(&mut trial);
            *func = trial;
            rewritten += 1;
        }
    }
    rewritten
}

/// Send `call`, whose answer is only appended, to `variant` with the
/// appending concatenation's left side, if that string is given away there.
fn send_one(func: &mut Func, call: ValueId, variant: &str) -> bool {
    let Some((block, appended, lhs)) = eligible_appending(func, call) else {
        return false;
    };
    // The variant answers the refused string wherever it refuses, and this
    // test, which goes on to test the call, is what throws.
    if !super::string_limit::tested_for_refusal(func, appended) {
        return false;
    }
    let OpKind::Call { args, frame, .. } = func.values[call.0 as usize].kind.clone() else {
        return false;
    };
    let mut args = args;
    args.push(lhs);
    func.values[call.0 as usize].kind = OpKind::Call {
        callee: Callee::Direct(variant.to_owned()),
        args,
        frame,
    };
    rename(func, appended, call);
    func.blocks[block].ops.retain(|op| *op != appended);
    true
}

/// A call to a raising copy, sent to its variant, goes on in its own block:
/// the variant answers the refused string wherever the copy would raise,
/// since a refusal past the limit is its only throw ([`refusal_transparent`]),
/// so the raise test after the call is never taken. The test goes, and the block it would
/// carry on in joins the call's, as the append follows the call where no
/// handler could take a raise.
fn settle_raising_call(func: &mut Func, call: ValueId) -> bool {
    let Some(at) = func
        .blocks
        .iter()
        .position(|block| block.ops.contains(&call))
    else {
        return false;
    };
    let block = &func.blocks[at];
    let Some(position) = block.ops.iter().position(|op| *op == call) else {
        return false;
    };
    if super::lower::raise_test(func, &block.ops[position..], &block.terminator).is_none() {
        return false;
    }
    let Terminator::Branch {
        else_target,
        else_args,
        ..
    } = &block.terminator
    else {
        return false;
    };
    let next = else_target.0 as usize;
    let entered = func
        .blocks
        .iter()
        .flat_map(|block| block.terminator.successors())
        .filter(|target| target.0 as usize == next)
        .count();
    if !else_args.is_empty() || next == at || entered != 1 || !func.blocks[next].params.is_empty() {
        return false;
    }
    let mut ops = std::mem::take(&mut func.blocks[next].ops);
    let terminator = std::mem::replace(&mut func.blocks[next].terminator, Terminator::Unreachable);
    let block = &mut func.blocks[at];
    block.ops.truncate(position + 1);
    block.ops.append(&mut ops);
    block.terminator = terminator;
    true
}

fn eligible_appending(func: &Func, call: ValueId) -> Option<(usize, ValueId, ValueId)> {
    let (block, appended, lhs) = appending(func, call)?;
    (defined_before(func, lhs, call) && gives_itself_away(func, block, call, appended, lhs))
        .then_some((block, appended, lhs))
}

/// The runtime helper that appends what `helper` would have answered,
/// without making it: `out + String(n)` is `nts_str_append_number(out, n)`,
/// and `out + quoteJSONString(s)`, where text.ts calls the escape kernel,
/// `nts_str_append_json_quoted(out, s)`. Each takes `out` over
/// (`own::consumes`) and keeps its method's rules.
fn fused(helper: &str) -> Option<&'static str> {
    Some(match helper {
        "nts_number_to_string" => "nts_str_append_number",
        "nts_str_at" => "nts_str_append_at",
        "nts_str_char_at" => "nts_str_append_char_at",
        "nts_string_from_char_code" => "nts_str_append_char_code",
        "nts_str_slice" => "nts_str_append_slice",
        "nts_json_quote" => "nts_str_append_json_quoted",
        _ => return None,
    })
}

/// Send each runtime-helper call in `func` whose answer is only appended to
/// the helper that appends it: `lhs + nts_number_to_string(n)` becomes
/// `nts_str_append_number(lhs, n)` where the call stands, and the
/// concatenation goes.
fn send_helper_appends(func: &mut Func) -> usize {
    let mut rewritten = 0;
    for call in appended_runtime_calls(func) {
        let OpKind::Call {
            callee: Callee::External(helper),
            args,
            ..
        } = func.values[call.0 as usize].kind.clone()
        else {
            continue;
        };
        let Some(writer) = fused(&helper) else {
            continue;
        };
        let Some((block, appended, lhs)) = appending(func, call) else {
            continue;
        };
        if !defined_before(func, lhs, call) {
            continue;
        }
        let mut arguments = vec![lhs];
        arguments.extend(args);
        func.values[call.0 as usize].kind = OpKind::Call {
            callee: Callee::External(writer.to_owned()),
            args: arguments,
            frame: None,
        };
        let rename = |value: ValueId| if value == appended { call } else { value };
        for block in &mut func.blocks {
            for &op in &block.ops {
                super::simplify::substitute(&mut func.values[op.0 as usize].kind, rename);
            }
            super::simplify::substitute_terminator(&mut block.terminator, rename);
        }
        func.blocks[block].ops.retain(|op| *op != appended);
        rewritten += 1;
    }
    rewritten
}

/// Whether the left side of the concatenation `appended`, onto which `call`'s
/// answer is appended, is a string its function gives away there: one it made
/// (or a literal), read by nothing between the call and the concatenation and
/// by nothing after. Sent to a variant, it is handed over at the call; a left
/// side that survives would have the variant borrow its string and copy all of
/// it at the first append, so such a call keeps calling the original. A
/// parameter is left out, since which ones are taken over is not known here.
fn gives_itself_away(
    func: &Func,
    block: usize,
    call: ValueId,
    appended: ValueId,
    lhs: ValueId,
) -> bool {
    let ops = &func.blocks[block].ops;
    let position = |wanted: ValueId| ops.iter().position(|op| *op == wanted);
    let (Some(at_call), Some(at_concat)) = (position(call), position(appended)) else {
        return false;
    };
    if at_call > at_concat
        || ops[at_call + 1..at_concat]
            .iter()
            .any(|op| super::operands_of(&func.values[op.0 as usize].kind).contains(&lhs))
    {
        return false;
    }
    let Ok(live) = super::liveness::analyze(func).map_err(super::liveness::Failure::for_optional)
    else {
        return false;
    };
    super::own::dies_at(func, &live, block, at_concat, lhs)
        && super::own::fresh(func, lhs, &FxHashMap::default(), &mut FxHashSet::default())
}

/// The concatenation that appends `call`'s answer: its block, itself, and
/// its left side.
fn appending(func: &Func, call: ValueId) -> Option<(usize, ValueId, ValueId)> {
    func.blocks.iter().enumerate().find_map(|(at, block)| {
        block
            .ops
            .iter()
            .find_map(|&op| match func.values[op.0 as usize].kind {
                OpKind::Binary {
                    op: BinOp::Concat,
                    lhs,
                    rhs,
                } if rhs == call => Some((at, op, lhs)),
                _ => None,
            })
    })
}

/// Whether `value` is available where `at` is evaluated: a parameter, or
/// defined earlier in `at`'s block or in a block that dominates it.
fn defined_before(func: &Func, value: ValueId, at: ValueId) -> bool {
    let block_of = |wanted: ValueId| {
        func.blocks
            .iter()
            .position(|block| block.ops.contains(&wanted) || block.params.contains(&wanted))
    };
    let (Some(defined), Some(used)) = (block_of(value), block_of(at)) else {
        return false;
    };
    if defined == used {
        let ops = &func.blocks[used].ops;
        if func.blocks[used].params.contains(&value) {
            return true;
        }
        let position = |wanted: ValueId| ops.iter().position(|op| *op == wanted);
        return position(value) < position(at);
    }
    let reachable = super::verify::reachable_blocks(func);
    let idom = super::verify::dominators(func, &reachable);
    let mut walk = idom[used];
    while let Some(block) = walk {
        if block.0 as usize == defined {
            return true;
        }
        walk = idom[block.0 as usize];
    }
    false
}
