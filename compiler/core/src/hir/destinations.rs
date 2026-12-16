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
    BinOp, Block, Callee, Func, HirType, ManagedType, Memory, Op, OpKind, Param, ParamShape,
    Program, Terminator, ValueId, reachable::Roots,
};

const STRING: HirType = HirType::Managed(ManagedType::String);

/// Reserve the consuming variants of original builders, then fold fresh native
/// chains before routing the remaining appends. A finite chain can otherwise
/// disappear into its last operand's destination variant, leaving a temporary
/// prefix the exact copy no longer sees.
pub(super) fn pass(
    program: &mut Program,
    provider: Memory,
    roots: Roots<'_>,
    backend: super::backend::Backend,
    foreign_counts: bool,
) {
    let exact = matches!(
        backend,
        super::backend::Backend::C | super::backend::Backend::Llvm
    );
    if provider != Memory::ReferenceCounting {
        if exact {
            for func in &mut program.funcs {
                super::concat::plan(func, None).apply(func);
            }
        }
        return;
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
            fold.apply(func);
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
            return;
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
            return;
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
                Some(super::concat::Reuse {
                    consumes: &consumes,
                    accumulation,
                    builders: appends_into_builders,
                }),
            )
        })
        .collect()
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
    // functions only handing on to each other gains nothing.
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
            if gain {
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
                        } => append_after(&mut variant, member, into),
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
                            } else {
                                append_after(&mut variant, member, into);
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
    let accumulated: BTreeSet<ValueId> = answers
        .iter()
        .filter(|(_, answer)| matches!(answer, ReturnedString::Accumulated(_)))
        .flat_map(|(&returned, _)| super::appended_results::location_of(&variant, returned))
        .collect();
    measure_from_entry(&mut variant, into, &accumulated);
    variant
}

/// Each length the variant reads of its accumulation, measured from where the
/// caller's string `into` ended on entry: what the original's own string
/// would have measured. The string-limit checks inside the variant then fail
/// exactly where the original's did; the caller checks the whole string after
/// the call returns (`send_appends`).
fn measure_from_entry(func: &mut Func, into: ValueId, accumulated: &BTreeSet<ValueId>) {
    let mut starts: Vec<(HirType, ValueId)> = Vec::new();
    for at in 0..func.blocks.len() {
        let mut position = 0;
        while position < func.blocks[at].ops.len() {
            let id = func.blocks[at].ops[position];
            let OpKind::Length(of) = func.values[id.0 as usize].kind else {
                position += 1;
                continue;
            };
            if of == into || !accumulated.contains(&of) {
                position += 1;
                continue;
            }
            let ty = func.values[id.0 as usize].ty.clone();
            let origin = func.values[id.0 as usize].origin.clone();
            let start = if let Some((_, start)) = starts.iter().find(|(known, _)| *known == ty) {
                *start
            } else {
                let start = push_typed(func, OpKind::Length(into), ty.clone(), &origin);
                let entry = &mut func.blocks[0].ops;
                let after = entry
                    .iter()
                    .position(|op| *op == into)
                    .map_or(0, |at| at + 1);
                entry.insert(after, start);
                if at == 0 && after <= position {
                    position += 1;
                }
                starts.push((ty.clone(), start));
                start
            };
            let total = push_typed(func, OpKind::Length(of), ty, &origin);
            func.values[id.0 as usize].kind = OpKind::Binary {
                op: BinOp::Sub,
                lhs: total,
                rhs: start,
            };
            func.blocks[at].ops.insert(position, total);
            position += 2;
        }
    }
}

/// A new value of type `ty` in `func`, not yet in any block.
fn push_typed(
    func: &mut Func,
    kind: OpKind,
    ty: HirType,
    origin: &nts_semantic_schema::Origin,
) -> ValueId {
    let id = ValueId(u32::try_from(func.values.len()).unwrap_or(u32::MAX));
    func.values.push(Op {
        kind,
        ty,
        origin: origin.clone(),
    });
    id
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
fn append_after(func: &mut Func, seed: ValueId, into: ValueId) {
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
    let rename = |value: ValueId| if value == seed { appended } else { value };
    for block in &mut func.blocks {
        for &op in &block.ops {
            super::simplify::substitute(&mut func.values[op.0 as usize].kind, rename);
        }
        super::simplify::substitute_terminator(&mut block.terminator, rename);
    }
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
}

/// `into + returned` before each return of `returned`, returned instead.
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
        if !wanted.contains(&callee) {
            continue;
        }
        let Some((block, appended, lhs)) = eligible_appending(func, call) else {
            continue;
        };
        let OpKind::Call { args, frame, .. } = func.values[call.0 as usize].kind.clone() else {
            continue;
        };
        measure_around_call(func, call, block, appended, lhs);
        let mut args = args;
        args.push(lhs);
        func.values[call.0 as usize].kind = OpKind::Call {
            callee: Callee::Direct(names[&callee].clone()),
            args,
            frame,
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

/// The string-limit check between `call` and the concatenation `appended`
/// once the call appends its answer onto `lhs` itself: `lhs` is measured
/// before the call takes it, and the answer's length is what the returned
/// string gained. The check then reads the whole string, as node's does after
/// the callee returns.
fn measure_around_call(
    func: &mut Func,
    call: ValueId,
    block: usize,
    appended: ValueId,
    lhs: ValueId,
) {
    let Some(between) = between(func, call, block, appended) else {
        return;
    };
    let Some(called) = func.blocks.iter().position(|it| it.ops.contains(&call)) else {
        return;
    };
    let mut before: Vec<(HirType, ValueId)> = Vec::new();
    let mut pre = |func: &mut Func, ty: HirType, origin: &nts_semantic_schema::Origin| {
        if let Some((_, value)) = before.iter().find(|(known, _)| *known == ty) {
            return *value;
        }
        let value = push_typed(func, OpKind::Length(lhs), ty.clone(), origin);
        let ops = &mut func.blocks[called].ops;
        let at = ops.iter().position(|op| *op == call).unwrap_or(0);
        ops.insert(at, value);
        before.push((ty, value));
        value
    };
    let mut renamed: FxHashMap<ValueId, ValueId> = FxHashMap::default();
    for op in between {
        let OpKind::Length(of) = func.values[op.0 as usize].kind else {
            continue;
        };
        let ty = func.values[op.0 as usize].ty.clone();
        let origin = func.values[op.0 as usize].origin.clone();
        if of == lhs {
            let value = pre(func, ty, &origin);
            renamed.insert(op, value);
        } else if of == call {
            let start = pre(func, ty.clone(), &origin);
            let total = push_typed(func, OpKind::Length(call), ty, &origin);
            func.values[op.0 as usize].kind = OpKind::Binary {
                op: BinOp::Sub,
                lhs: total,
                rhs: start,
            };
            for it in &mut func.blocks {
                if let Some(at) = it.ops.iter().position(|value| *value == op) {
                    it.ops.insert(at, total);
                    break;
                }
            }
        }
    }
    if renamed.is_empty() {
        return;
    }
    let rename = |value: ValueId| renamed.get(&value).copied().unwrap_or(value);
    for it in &mut func.blocks {
        for &op in &it.ops {
            super::simplify::substitute(&mut func.values[op.0 as usize].kind, rename);
        }
        super::simplify::substitute_terminator(&mut it.terminator, rename);
        it.ops.retain(|op| !renamed.contains_key(op));
    }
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
/// `nts_str_append_number(lhs, n)` where the concatenation stands, and the
/// call goes.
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
        let Some((_, appended, lhs)) = appending(func, call) else {
            continue;
        };
        if !defined_before(func, lhs, call) {
            continue;
        }
        // Where the concatenation stood, after the string-limit check that
        // precedes it: the helper is pure, and its answer is read nowhere else.
        let mut arguments = vec![lhs];
        arguments.extend(args);
        func.values[appended.0 as usize].kind = OpKind::Call {
            callee: Callee::External(writer.to_owned()),
            args: arguments,
            frame: None,
        };
        for block in &mut func.blocks {
            block.ops.retain(|op| *op != call);
        }
        rewritten += 1;
    }
    rewritten
}

/// Whether the left side of the concatenation `appended`, onto which `call`'s
/// answer is appended, is a string its function gives away there: one it made
/// (or a literal), read by nothing between the call and the concatenation but
/// the string-limit check's measure of it, and by nothing after. Sent to a
/// variant, it is handed over at the call; a left side that survives would
/// have the variant borrow its string and copy all of it at the first append,
/// so such a call keeps calling the original. A parameter is left out, since
/// which ones are taken over is not known here.
fn gives_itself_away(
    func: &Func,
    block: usize,
    call: ValueId,
    appended: ValueId,
    lhs: ValueId,
) -> bool {
    let Some(between) = between(func, call, block, appended) else {
        return false;
    };
    let read_between = between.iter().any(|&op| {
        !matches!(func.values[op.0 as usize].kind, OpKind::Length(of) if of == lhs)
            && super::operands_of(&func.values[op.0 as usize].kind).contains(&lhs)
    });
    if read_between {
        return false;
    }
    let Some(at_concat) = func.blocks[block].ops.iter().position(|op| *op == appended) else {
        return false;
    };
    let Ok(live) = super::liveness::analyze(func).map_err(super::liveness::Failure::for_optional)
    else {
        return false;
    };
    super::own::dies_at(func, &live, block, at_concat, lhs)
        && super::own::fresh(func, lhs, &FxHashMap::default(), &mut FxHashSet::default())
}

/// The operations from just after `call` to just before the concatenation
/// `appended` in block `block`: the rest of the call's block, every block on a
/// path between the two, and the concatenation's block up to it. `None` where
/// no such path is the only way between them -- the concatenation comes
/// first, a block on the way also leaves for another, or the way loops.
///
/// The way is the call's block alone, or that block's string-limit check: a
/// branch whose other arm throws, and the arms that measure a bounded side.
fn between(func: &Func, call: ValueId, block: usize, appended: ValueId) -> Option<Vec<ValueId>> {
    let called = func.blocks.iter().position(|it| it.ops.contains(&call))?;
    let at_call = func.blocks[called].ops.iter().position(|op| *op == call)?;
    let at_concat = func.blocks[block]
        .ops
        .iter()
        .position(|op| *op == appended)?;
    if called == block {
        return (at_call < at_concat)
            .then(|| func.blocks[block].ops[at_call + 1..at_concat].to_vec());
    }
    // Blocks reachable from the call's without passing the concatenation's,
    // which reach it: the way between. Any other block reached leaves the
    // function without the concatenation (a throw) and reads nothing here.
    let mut ops = func.blocks[called].ops[at_call + 1..].to_vec();
    let reaching = |from: usize| -> bool {
        let mut seen = FxHashSet::default();
        let mut front = vec![from];
        while let Some(at) = front.pop() {
            if at == block {
                return true;
            }
            if at == called || !seen.insert(at) {
                continue;
            }
            front.extend(
                func.blocks[at]
                    .terminator
                    .successors()
                    .into_iter()
                    .map(|next| next.0 as usize),
            );
        }
        false
    };
    let mut seen = FxHashSet::default();
    let mut front: Vec<usize> = func.blocks[called]
        .terminator
        .successors()
        .into_iter()
        .map(|next| next.0 as usize)
        .collect();
    while let Some(at) = front.pop() {
        if at == called {
            return None;
        }
        if at == block || !reaching(at) || !seen.insert(at) {
            continue;
        }
        if !func.blocks[at].params.is_empty() {
            return None;
        }
        ops.extend(func.blocks[at].ops.iter().copied());
        front.extend(
            func.blocks[at]
                .terminator
                .successors()
                .into_iter()
                .map(|next| next.0 as usize),
        );
    }
    if !reaching_only_through(func, called, block, &seen) || !func.blocks[block].params.is_empty() {
        return None;
    }
    ops.extend(func.blocks[block].ops[..at_concat].iter().copied());
    Some(ops)
}

/// Whether every predecessor of `block` is `called` or one of `way`, so the
/// concatenation runs only after the call.
fn reaching_only_through(func: &Func, called: usize, block: usize, way: &FxHashSet<usize>) -> bool {
    func.blocks.iter().enumerate().all(|(at, it)| {
        !it.terminator
            .successors()
            .iter()
            .any(|next| next.0 as usize == block)
            || at == called
            || way.contains(&at)
    })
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
