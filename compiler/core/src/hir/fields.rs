//! What an object's field can hold.
//!
//! # Why a field is worth analyzing
//!
//! A read of a field is a wall in exactly the way a call used to be. Every
//! `this.count`, every captured variable in a closure, every element of a
//! record comes back as TOP — so `this.count + 1` is floating point, `x |
//! 0` after it is a library call, and a loop that touches an object pays a
//! double round trip per iteration for arithmetic that fits in a register.
//!
//! That is not a small class of program. It is every program that uses objects.
//!
//! # Why it is sound
//!
//! Internal fields hold the join of this program's stores. Fields reachable
//! across the native boundary can also be written by callers; their contents
//! are unknown and their numeric storage must retain its declared width.
//!
//! Zero is joined in because that is what the allocator leaves in storage.
//! This is a storage fact, not proof that a JavaScript read is initialized:
//! a definite-assignment assertion or an escaping constructor can expose an
//! unwritten field, whose JavaScript value is undefined. Read licensing and
//! absence folding need an initialization proof or undefined-capable storage;
//! these numeric facts grant neither.
//!
//! # Aliasing, and why base-first makes it easy
//!
//! A store through a `Shape *` may land in a `Square`, so a read of `Square`'s
//! field must see it. Base-first layout makes the condition exact and cheap:
//! two layouts share a field's storage when they agree on every field up to and
//! including it, because that is precisely when a pointer to one is a pointer
//! to the other with the same offsets.

use rustc_hash::{FxHashMap, FxHashSet};

use super::facts::Facts;
use super::flow::Analysis;
use super::{Field, HirType, ManagedType, OpKind, Program, PropertyKey};

/// The machine type each `(layout, field)` was narrowed to.
///
/// By layout rather than by type, because it is a decision about *storage* and
/// storage is what a layout is.
pub type FieldWidths = FxHashMap<(usize, u32), HirType>;

/// What each `(type, field)` can hold.
///
/// Keyed by type rather than by layout, because a `FieldGet` names a type and
/// looking the layout up again at every read would be a search per query. One
/// layout can answer for several types -- structural typing gives `Point` and
/// the anonymous `{ x: number; y: number }` one layout -- so every one of them
/// gets the same entry.
pub type FieldFacts = FxHashMap<(super::TypeId, u32), Facts>;

/// Join every store into every field it can reach.
/// A starting fact for every number field, so that none of them is *absent*.
///
/// The value is the allocator's zero, and the value is not the point:
/// [`analyze`] joins that zero in every round anyway, so seeding `BOTTOM` here
/// gives an identical program -- verified by mutation, which no test and no
/// example could tell apart. **What matters is that the entry exists.**
/// `field_facts` answers TOP for a key it does not hold, so an empty map makes
/// every field read unknown in round one, and a field whose value depends on
/// its own then converges to TOP and stays there.
///
/// `Ball` in Are We Fast Yet is the case: `this.x += this.xVel` makes both
/// fields depend on themselves, so round one read TOP, round one *published*
/// TOP, and every round after agreed. Four `double`s where the C++ and Java
/// references both declare `int32`, on the row 0049 carries at 1.60x. `Random`
/// in the same program narrowed fine, because `(seed * 1309 + 13849) & 65535`
/// is bounded whatever its input was -- which is what made this look like a
/// property of `Ball` rather than of the seed.
///
/// The same fix `Crossing::returns` already carries, whose comment says it in
/// one line: "BOTTOM rather than absent, for the same reason parameters start
/// there: an absent entry reads as TOP at the use, and a function whose result
/// depends on its own result then converges to TOP."
#[must_use]
pub(super) fn initial(program: &Program, exposed: &FxHashSet<(usize, u32)>) -> FieldFacts {
    let mut facts: FieldFacts = FxHashMap::default();
    for (at, layout) in program.layouts.iter().enumerate() {
        for field in 0..u32::try_from(layout.fields.len()).unwrap_or(0) {
            if !is_number(program, at, field) {
                continue;
            }
            let held = if exposed.contains(&(at, field)) {
                Facts::TOP
            } else {
                Facts::constant(0.0)
            };
            for ty in &layout.types {
                facts.insert((*ty, field), held);
            }
        }
    }
    facts
}

#[must_use]
pub(super) fn analyze(
    storage: &StorageGroups<'_>,
    analyses: &[Analysis],
    exposed: &FxHashSet<(usize, u32)>,
) -> FieldFacts {
    let program = storage.program;
    // By layout while collecting, because a store names one type and the
    // aliasing question is about layouts. Expanded to types at the end.
    //
    // **What each function observed, not what it stored.** A field's fact is
    // what a read can find in it, and a read finds what was there where
    // control could leave the code that wrote it: a call, a return, a read
    // through another reference (`flow::Analysis::observed`). A value stored
    // and overwritten through the same reference before any of those is in no
    // read's answer. `Ball` stores `this.x + this.xVel` and clamps it to the
    // box before anything can look, so its coordinates hold `[0, 500]` -- and
    // the join of its stores, which reads itself, has no bound at all once the
    // whole-program fixpoint widens it. What the storage must be able to hold
    // is a different question, and [`representations`] still asks every store.
    let mut stored: FxHashMap<(usize, u32), Facts> = FxHashMap::default();

    for analysis in analyses {
        for ((ty, field), facts) in analysis.observed() {
            let Some(layout) = storage.layouts.of(ty) else {
                continue;
            };
            // A managed field holds a pointer, and the numeric domain has
            // nothing to say about one.
            if !is_number(program, layout, *field) {
                continue;
            }
            let entry: &mut Facts = stored.entry((layout, *field)).or_insert(Facts::BOTTOM);
            *entry = entry.join(*facts);
        }
    }

    // Every layout sharing the prefix sees the same stores and allocator zero.
    let held = storage.fold(Facts::constant(0.0), |facts, place| {
        #[cfg(test)]
        tests::record_storage_member_visit();
        facts.join(stored.get(&place).copied().unwrap_or(Facts::BOTTOM))
    });
    let mut visible: FieldFacts = FxHashMap::default();
    for (at, layout) in program.layouts.iter().enumerate() {
        for (field, group) in storage.fields(at) {
            if !is_number(program, at, field) {
                continue;
            }
            let facts = if exposed.contains(&(at, field)) {
                Facts::TOP
            } else {
                held[group]
            };
            for ty in &layout.types {
                visible.insert((*ty, field), facts);
            }
        }
    }
    visible
}

/// Give every field the narrowest machine type every store into it allows.
///
/// # Why a field is the place this matters most
///
/// A `number` field is a double because `number` is a double. But a program
/// that puts small whole numbers in a field puts them there *every time* — and
/// the join over every store says so. `Ball` in Are We Fast Yet holds four
/// coordinates that never leave `int32`, so the C++ port declares four
/// `int32_t` and this compiler was declaring four `double`: twice the object,
/// twice the memory traffic, and floating-point arithmetic for values that fit
/// in a register.
///
/// Unlike specializing a *local*, this changes the object's layout, so it has
/// to hold for every layout that shares the field's storage — which base-first
/// makes exact: a store through a `Shape *` lands in a `Square`, and the two
/// must agree on the width or the store writes four bytes where the read wants
/// eight.
///
/// # Why it is exact rather than lossy
///
/// The store is a truncation the analysis proved is not one: every value that
/// reaches the field is a whole number inside the range, so the cast is the
/// identity on every value the program can produce. A field that might hold a
/// fraction, a NaN, an infinity, or a negative zero keeps its double — `-0`
/// especially, because an integer slot cannot hold it and `1 / -0` can tell.
#[must_use]
pub(super) fn representations(
    storage: &StorageGroups<'_>,
    analyses: &[Analysis],
    exposed: &FxHashSet<(usize, u32)>,
) -> FieldWidths {
    let program = storage.program;
    // What every store into each field, by layout, is worth.
    let mut stored: FxHashMap<(usize, u32), Facts> = FxHashMap::default();
    for (index, func) in program.funcs.iter().enumerate() {
        for op in &func.values {
            let OpKind::FieldSet {
                object,
                field,
                value,
            } = &op.kind
            else {
                continue;
            };
            let Some(layout) = storage.layouts.of(&func.values[object.0 as usize].ty) else {
                continue;
            };
            if !is_number(program, layout, *field) {
                continue;
            }
            let entry: &mut Facts = stored.entry((layout, *field)).or_insert(Facts::BOTTOM);
            *entry = entry.join(analyses[index].get(*value));
        }
    }

    // Decided against the *original* types, then applied: narrowing one field
    // changes what `shares_storage` says about the fields after it, and a
    // decision that depended on a decision would depend on the order.
    // Allocator zero covers every layout with no store.
    let held = storage.fold(Facts::constant(0.0), |facts, place| {
        facts.join(stored.get(&place).copied().unwrap_or(Facts::BOTTOM))
    });
    let mut narrowed = FxHashMap::default();
    for (at, layout) in program.layouts.iter().enumerate() {
        for (field, group) in storage.fields(at) {
            // Only a `number`: a written field held at its kind's width
            // (`super::written_storage`) has it already, a `Float32` included.
            if exposed.contains(&(at, field)) || layout.fields[field as usize].ty != HirType::NUMBER
            {
                continue;
            }
            let Some(bits) = width_for(held[group]) else {
                continue;
            };
            narrowed.insert((at, field), HirType::Int { bits, signed: true });
        }
    }
    keep_arms_together(program, &storage.layouts, &mut narrowed);
    narrowed
}

/// A field several arms of one read share must narrow in every arm or in none.
///
/// **This is a soundness rule and not an optimisation.** `SharedFieldGet` and
/// `OpenFieldGet` both require their arms to agree about the member's
/// *representation*, and the decision above is per `(layout, field)`:
/// `shares_storage` groups layouts that put a field at the same offset, which is
/// exactly what an open read's arms do **not** do. So nothing above relates them,
/// and narrowing one arm and not another falsifies the op's precondition.
///
/// It is not a theoretical hazard. `blockers/union-members-lay-fields-out-differently`
/// has `A | B` whose `tail` agrees behind an `at` that does not, and the first
/// version of the open read produced
///
/// ```text
/// invalid HIR: StoreType { func: "pastADisagreement", what: "an open field read",
///                          expected: Int { bits: 32 }, found: Float { bits: 64 } }
/// ```
///
/// -- `hir::verify`'s own per-arm rule, catching the pass that moved the layouts
/// out from under the op. Dropping the narrowing is the conservative repair and
/// costs a wider field in exactly the programs where the arms could not have been
/// narrowed as a unit anyway.
pub(super) fn keep_arms_together(
    program: &Program,
    layouts: &LayoutIndex,
    narrowed: &mut FieldWidths,
) {
    let mut drop: Vec<(usize, u32)> = Vec::new();
    for func in &program.funcs {
        for op in &func.values {
            // Both ops, and both for the same reason: the arms are one unit
            // whether or not they agree about the index.
            let group: Vec<(super::TypeId, u32)> = match &op.kind {
                OpKind::SharedFieldGet { arms, field, .. } => {
                    arms.iter().map(|ty| (*ty, *field)).collect()
                }
                OpKind::OpenFieldGet { arms, .. } | OpKind::OpenFieldSet { arms, .. } => {
                    arms.iter().map(|arm| (arm.ty, arm.field)).collect()
                }
                _ => continue,
            };
            let places: Vec<(usize, u32)> = group
                .iter()
                .filter_map(|(ty, field)| {
                    layouts
                        .of(&HirType::Managed(super::ManagedType::Object(*ty)))
                        .map(|layout| (layout, *field))
                })
                .collect();
            if places.len() != group.len() {
                continue;
            }
            let first = narrowed.get(&places[0]);
            if !places.iter().all(|place| narrowed.get(place) == first) {
                drop.extend(places);
            }
        }
    }
    for place in drop {
        narrowed.remove(&place);
    }
}

/// The width a field's contents fit in, if any.
fn width_for(held: Facts) -> Option<u8> {
    if held.is_bottom() || !held.integral() || held.maybe_nan || held.maybe_negative_zero {
        return None;
    }
    if held.lo >= -2_147_483_648.0 && held.hi <= 2_147_483_647.0 {
        Some(32)
    } else if held.lo >= super::facts::SAFE_MIN && held.hi <= super::facts::SAFE_MAX {
        // Past 2^53 an `f64` cannot tell adjacent integers apart, so there is
        // nothing to prove and nothing to represent.
        Some(64)
    } else {
        None
    }
}

/// Apply what [`representations`] decided, to the layouts and to every read.
///
/// A `FieldGet` carries the type it produces, and everything downstream reads
/// that rather than the layout — so the two have to move together or the
/// emitter declares an `int32_t` member and assigns a `double` local from it.
pub fn narrow(program: &mut Program, narrowed: &FieldWidths) -> usize {
    if narrowed.is_empty() {
        return 0;
    }
    for ((layout, field), ty) in narrowed {
        if let Some(slot) = program.layouts[*layout].fields.get_mut(*field as usize) {
            slot.ty = ty.clone();
        }
    }

    // By type id, since that is what a read names.
    let mut by_type: FieldTypes = FxHashMap::default();
    for ((layout, field), ty) in narrowed {
        for id in &program.layouts[*layout].types {
            by_type.insert((*id, *field), ty.clone());
        }
    }

    let mut retyped = 0;
    for func in &mut program.funcs {
        for index in 0..func.values.len() {
            let narrowed = match &func.values[index].kind {
                OpKind::FieldGet { object, field } => {
                    let HirType::Managed(ManagedType::Object(id)) =
                        func.values[object.0 as usize].ty
                    else {
                        continue;
                    };
                    by_type.get(&(id, *field)).cloned()
                }
                // **A shared read names its arms, not its operand's type.** Its
                // operand is erased, so the lookup above finds nothing and the
                // op kept the width lowering gave it while the layouts moved
                // underneath -- a `double` local read out of an `int32_t` member,
                // which is the exact sentence this function's header warns about
                // and which the C backend refuses as `NTS2006 a shared field read
                // at a type its arms do not declare`. Found by a two-class union,
                // a shape no fixture had: every union fixture here is interfaces
                // and object literals, whose fields nothing narrows.
                //
                // **Every arm, and not just the first.** The op's precondition is
                // that the arms agree about this field's *representation*, and
                // narrowing is per `(layout, field)` -- so it can narrow one arm
                // and not another and quietly falsify it. Retyping on arm zero
                // alone would then emit a load at a width the other arm does not
                // hold. When they disagree the op is left as it was, and the
                // backend's own check is what says so.
                OpKind::SharedFieldGet { arms, field, .. } => {
                    let mut agreed: Option<HirType> = None;
                    let mut all = true;
                    for arm in arms {
                        match by_type.get(&(*arm, *field)) {
                            Some(ty) if agreed.as_ref().is_none_or(|seen| seen == ty) => {
                                agreed = Some(ty.clone());
                            }
                            _ => all = false,
                        }
                    }
                    if all { agreed } else { None }
                }
                // The same, per arm. An open read's arms disagree about *where*
                // and must agree about *what*, so narrowing them apart falsifies
                // the op just as surely -- and here each arm carries its own
                // index, so the lookup is `(arm.ty, arm.field)` and not one field
                // number shared across the set.
                OpKind::OpenFieldGet { arms, .. } => {
                    let mut agreed: Option<HirType> = None;
                    let mut all = true;
                    for arm in arms {
                        match by_type.get(&(arm.ty, arm.field)) {
                            Some(ty) if agreed.as_ref().is_none_or(|seen| seen == ty) => {
                                agreed = Some(ty.clone());
                            }
                            _ => all = false,
                        }
                    }
                    if all { agreed } else { None }
                }
                _ => continue,
            };
            if let Some(ty) = narrowed {
                func.values[index].ty = ty;
                retyped += 1;
            }
        }
    }
    retyped
}

/// The machine type of each `(type, field)`, for the reads that name one.
type FieldTypes = FxHashMap<(super::TypeId, u32), HirType>;

/// How long the array each parameter points at can be, per function and slot.
///
/// The mirror of [`lengths`] for the other way a reference arrives. A method
/// reading `this.flags` has no allocation in front of it, and neither does one
/// that takes `flags` as an argument — and the second is the shape of every
/// function handed a buffer to work on. `Sieve#sieve(flags, size)` is the case:
/// the array is five thousand long and the only caller says so, but inside the
/// function nothing does, so both of its inner loops kept a bounds check.
///
/// # Where it stops
///
/// - **A root.** Its callers are outside the compiled set, so what they pass is
///   not knowable. [`super::guards`] is how a root gets facts about a *number*
///   parameter anyway; there is no equivalent for a length, because testing one
///   at the boundary would mean specializing the body on it.
/// - **A program whose arrays can grow.** An array handed on can come back
///   longer, and the object does not move, so every reference sees the new
///   length. See [`super::arrays_can_grow`].
///
/// Only what is *allocated* counts. A null contributes no length, for the same
/// reason it contributes none to a field: reading through it faults, and so
/// would the bounds check that read its length.
pub(super) fn parameter_lengths(
    program: &Program,
    analyses: &[Analysis],
    outward: &rustc_hash::FxHashSet<&str>,
) -> Vec<Vec<Facts>> {
    let mut known: Vec<Vec<Facts>> = program
        .funcs
        .iter()
        .map(|func| {
            let unseen = outward.contains(func.name.as_str());
            func.params
                .iter()
                .map(|param| {
                    if unseen || !matches!(param.ty, HirType::Managed(ManagedType::Array(_))) {
                        Facts::TOP
                    } else {
                        // A least fixpoint over what the callers pass, so a
                        // parameter no call reaches stays at BOTTOM rather than
                        // claiming a length nobody gave it.
                        Facts::BOTTOM
                    }
                })
                .collect()
        })
        .collect();
    // The analyses' own answer rather than asking again: under
    // `bounds::prove_stores_cannot_grow` they were run assuming nothing grows,
    // and a second opinion here would undo the assumption for parameters only.
    if analyses.iter().any(Analysis::growable) {
        return program
            .funcs
            .iter()
            .map(|func| vec![Facts::TOP; func.params.len()])
            .collect();
    }

    let by_name: FxHashMap<&str, usize> = program
        .funcs
        .iter()
        .enumerate()
        .map(|(index, func)| (func.name.as_str(), index))
        .collect();
    let in_slot = program.slot_targets();

    for (caller, func) in program.funcs.iter().enumerate() {
        for op in &func.values {
            let OpKind::Call { callee, args, .. } = &op.kind else {
                continue;
            };
            for target in super::interprocedural::targets_of(callee, &by_name, &in_slot) {
                for (slot, arg) in args.iter().enumerate() {
                    let Some(entry) = known[target].get_mut(slot) else {
                        continue;
                    };
                    if *entry == Facts::TOP {
                        continue;
                    }
                    *entry = entry.join(allocated_length(func, &analyses[caller], *arg));
                }
            }
        }
    }
    known
}

/// How long the array in each `(type, field)` is, where that is knowable.
///
/// The length of an array a *field* points at is not written down where the
/// read is -- unlike a local, which has its allocation in front of it. So this
/// is the only way an index into `this.flags` can be proven in bounds, and
/// every remaining bounds check in the Are We Fast Yet micro benchmarks is one
/// of those.
///
/// The soundness condition is [`super::allocated_length_is_exact`]'s, applied
/// program-wide: an array whose reference is handed to a call may come back
/// longer, and the object does not move, so every reference sees the new
/// length.
#[must_use]
pub fn lengths(program: &Program, analyses: &[Analysis]) -> FieldFacts {
    let storage = StorageGroups::build(program);
    let layouts = &storage.layouts;
    let mut stored: FxHashMap<(usize, u32), Facts> = FxHashMap::default();
    let mut grown: rustc_hash::FxHashSet<(usize, u32)> = rustc_hash::FxHashSet::default();

    for (index, func) in program.funcs.iter().enumerate() {
        for op in &func.values {
            // A let-chain rather than the `let ... else { continue }` this used to
            // be, and the difference is load-bearing: that `continue` skipped the
            // rest of the loop body, and the escape check below now lives there.
            // A field store whose *object* has no layout is exactly the closure
            // frame this pass has to notice, so keeping the `continue` would have
            // skipped the check for the one case it was added for.
            if let OpKind::FieldSet {
                object,
                field,
                value,
            } = &op.kind
                && let Some(layout) = layouts.of(&func.values[object.0 as usize].ty)
            {
                let entry: &mut Facts = stored.entry((layout, *field)).or_insert(Facts::BOTTOM);
                *entry = entry.join(allocated_length(func, &analyses[index], *value));
            }

            // A reference that leaves the function can be **shrunk** by whatever
            // receives it, and a length this pass records is read by `bounds.rs`
            // as a lower bound -- so a check removed against it reads past the end
            // once the array is shorter.
            //
            // This asked only about a **call argument** whose operand was itself a
            // `FieldGet`, which is most spellings and not all of them. A closure
            // captures by storing into its frame, so `const xs = h.items` followed
            // by `xs.length = 0` inside the closure puts the `FieldGet` in a field
            // *store* and hands the frame to the call. The field kept its recorded
            // length, the check was removed, and `h.items[5]` read a stale element
            // where node answers `undefined` --
            // `outcomes/a-bounds-check-removed-past-a-closures-shrink`.
            //
            // So the question is asked of every operand, through the shared escape
            // test. Note what is deliberately *not* here: a growing store does not
            // invalidate a field's length, because growth cannot make a check
            // wrongly removable when the length is a lower bound, and
            // `this.items[i] = v` is the shape every remaining Are We Fast Yet
            // bounds check is in. That is the one clause by which this and
            // `allocated_length_is_exact` differ, and it is not caution on either
            // side -- see [`super::use_keeps_the_array_here`].
            for operand in super::operands_of(&op.kind) {
                if super::use_keeps_the_array_here(operand, &op.kind) {
                    continue;
                }
                let OpKind::FieldGet { object, field } = &func.values[operand.0 as usize].kind
                else {
                    continue;
                };
                if let Some(layout) = layouts.of(&func.values[object.0 as usize].ty) {
                    grown.insert((layout, *field));
                }
            }
        }
        // And every operand of an edge: a block argument is an alias whose
        // uses this loop never sees, so `const a = c ? h.items : other;
        // a.pop()` shrank the field's array through the parameter
        // (`super::carried_by_an_edge`).
        for (at, op) in func.values.iter().enumerate() {
            let value = super::ValueId(u32::try_from(at).unwrap_or(u32::MAX));
            if let OpKind::FieldGet { object, field } = &op.kind
                && super::carried_by_an_edge(func, value)
                && let Some(layout) = layouts.of(&func.values[object.0 as usize].ty)
            {
                grown.insert((layout, *field));
            }
        }
    }

    // A layout with no known store, or an array that can shrink through any
    // layout in the group, gives the shared slot no known length.
    let lengths = storage.fold(Facts::BOTTOM, |length, place| {
        if grown.contains(&place) {
            Facts::TOP
        } else {
            length.join(stored.get(&place).copied().unwrap_or(Facts::TOP))
        }
    });
    let mut visible: FieldFacts = FxHashMap::default();
    for (at, layout) in program.layouts.iter().enumerate() {
        for (field, group) in storage.fields(at) {
            if !matches!(
                layout.fields[field as usize].ty,
                HirType::Managed(ManagedType::Array(_))
            ) {
                continue;
            }
            let length = lengths[group];
            if length.is_bottom() || length == Facts::TOP {
                continue;
            }
            for ty in &layout.types {
                visible.insert((*ty, field), length);
            }
        }
    }
    visible
}

/// How long the array a value refers to is, where that is written down.
///
/// `new Array(8)` says it. So does `new Array(8).fill(true)`: `fill` returns the
/// array it was handed, which is why `xs.fill(0).length` means something, and it
/// is how three of the Are We Fast Yet benchmarks make their working set.
fn allocated_length(func: &super::Func, analysis: &Analysis, value: super::ValueId) -> Facts {
    let mut at = value;
    for _ in 0..8 {
        match &func.values[at.0 as usize].kind {
            OpKind::ArrayNew { length, .. } => return analysis.get(*length),
            // The absent reference contributes no length, and excluding it
            // costs no safety: reading `length` through a null array faults,
            // and so does the bounds check that would have read it. A
            // constructor writing `this.rows = null` before the real array
            // arrives is otherwise enough to make every index into that field
            // checked forever.
            OpKind::ConstNull | OpKind::ConstUndefined => return Facts::BOTTOM,
            OpKind::Call {
                callee: super::Callee::External(name),
                args,
                ..
            } if RETURNS_ITS_ARRAY.contains(&name.as_str()) => match args.first() {
                Some(receiver) => at = *receiver,
                None => return Facts::TOP,
            },
            _ => return Facts::TOP,
        }
    }
    Facts::TOP
}

/// Runtime helpers that hand back the array they were given.
pub(super) const RETURNS_ITS_ARRAY: &[&str] = &[
    "nts_array_fill",
    "nts_array_fill_bool",
    "nts_array_fill_ref",
    "nts_array_fill_foreign",
    "nts_array_reverse",
    "nts_array_reverse_ref",
    "nts_array_sort_str",
];

/// Whether two layouts put `field` at the same place, holding the same thing.
///
/// Agreement on the whole prefix, which under base-first layout is exactly when
/// a pointer to one is a pointer to the other with matching offsets. Agreeing
/// on the field alone would not do: two classes can both have a third field
/// named `n` with different second fields, and then no pointer converts between
/// them and no store aliases.
pub(super) fn shares_storage(one: &super::Layout, other: &super::Layout, field: u32) -> bool {
    #[cfg(test)]
    tests::record_storage_member_visit();
    let upto = field as usize;
    if one.fields.len() <= upto || other.fields.len() <= upto {
        return false;
    }
    one.fields[..=upto]
        .iter()
        .zip(&other.fields[..=upto])
        .all(|(mine, theirs)| storage_key(mine) == storage_key(theirs))
}

fn storage_key(field: &Field) -> (&PropertyKey, &HirType) {
    (&field.name, &field.ty)
}

type FieldPlace = (usize, u32);

/// Storage identity for one immutable revision of the layouts. Intern each
/// field prefix by its preceding prefix and its final field. Equal prefixes
/// then share one group, so joining stores visits each field once.
#[derive(Debug)]
pub(super) struct StorageGroups<'p> {
    pub(super) program: &'p Program,
    pub(super) layouts: LayoutIndex,
    by_layout: Vec<Vec<usize>>,
    members: Vec<Vec<FieldPlace>>,
}

impl<'p> StorageGroups<'p> {
    pub(super) fn build(program: &'p Program) -> Self {
        let mut prefixes = FxHashMap::default();
        let mut members = Vec::new();
        let by_layout = program
            .layouts
            .iter()
            .enumerate()
            .map(|(at, layout)| {
                let mut parent = None;
                (0..)
                    .zip(&layout.fields)
                    .map(|(index, field)| {
                        let group =
                            *prefixes
                                .entry((parent, storage_key(field)))
                                .or_insert_with(|| {
                                    let group = members.len();
                                    members.push(Vec::new());
                                    group
                                });
                        members[group].push((at, index));
                        parent = Some(group);
                        group
                    })
                    .collect()
            })
            .collect();
        Self {
            program,
            layouts: LayoutIndex::build(program),
            by_layout,
            members,
        }
    }

    pub(super) fn of(&self, layout: usize, field: u32) -> Option<usize> {
        self.by_layout[layout].get(field as usize).copied()
    }

    pub(super) fn fields(&self, layout: usize) -> impl Iterator<Item = (u32, usize)> + '_ {
        (0..).zip(self.by_layout[layout].iter().copied())
    }

    pub(super) fn members(&self, group: usize) -> &[FieldPlace] {
        &self.members[group]
    }

    pub(super) fn groups(&self) -> impl Iterator<Item = &[FieldPlace]> {
        self.members.iter().map(Vec::as_slice)
    }

    fn fold<T: Clone>(&self, seed: T, mut join: impl FnMut(T, FieldPlace) -> T) -> Vec<T> {
        self.groups()
            .map(|members| members.iter().copied().fold(seed.clone(), &mut join))
            .collect()
    }
}

/// Whether a field holds a number, which is the only thing this domain models.
fn is_number(program: &Program, layout: usize, field: u32) -> bool {
    program.layouts[layout]
        .fields
        .get(field as usize)
        .is_some_and(|field| matches!(field.ty, HirType::Float { .. } | HirType::Int { .. }))
}

/// Which layout each object type belongs to.
#[derive(Debug)]
pub struct LayoutIndex(FxHashMap<super::TypeId, usize>);

impl LayoutIndex {
    /// Read the layouts once, so that every question after is a lookup.
    ///
    /// This is a whole-program question asked per *operation*: which layout a
    /// field store writes into, which one an external call could hand to the
    /// runtime. Answering it by searching the layout list is a scan per
    /// operation, and both of those walks run once per round of the
    /// interprocedural fixpoint -- so the search was multiplied by the number
    /// of layouts, the number of operations and the number of rounds at once.
    #[must_use]
    pub fn build(program: &Program) -> Self {
        let mut of_type = FxHashMap::default();
        for (at, layout) in program.layouts.iter().enumerate() {
            for ty in &layout.types {
                // First wins, as `position` did: a type claimed by two layouts
                // belongs to the earlier one for every reader of this.
                of_type.entry(*ty).or_insert(at);
            }
        }
        Self(of_type)
    }

    /// Where this type's layout is, if it has one.
    #[must_use]
    pub fn of(&self, ty: &HirType) -> Option<usize> {
        let HirType::Managed(ManagedType::Object(id)) = ty else {
            return None;
        };
        self.0.get(id).copied()
    }

    /// Where this class's layout is, if it has one.
    pub(super) fn of_class(&self, id: super::TypeId) -> Option<usize> {
        self.0.get(&id).copied()
    }
}

/// The one closure class a field can hold, where a field holds only one.
///
/// Keyed like [`FieldFacts`] and for the same reason: a read names a type, and
/// looking the layout up again at every query would be a search per call site.
pub type FieldClosures = FxHashMap<(super::TypeId, u32), super::TypeId>;

/// What a value stored into a field says about which closure it is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Held {
    /// Nothing has been stored, or what was stored is absent — `undefined` or
    /// `null`. A field that only ever holds these is never *called*, so it
    /// contributes no candidate rather than making the answer unknown.
    Absent,
    One(super::TypeId),
    Many,
}

impl Held {
    fn join(self, other: Self) -> Self {
        match (self, other) {
            (Self::Absent, keep) | (keep, Self::Absent) => keep,
            (Self::One(one), Self::One(two)) if one == two => Self::One(one),
            _ => Self::Many,
        }
    }
}

/// Which closure class a value is, where that is decidable from the value alone.
///
/// A closure's type names its class, exactly as an object's does — see
/// [`OpKind::ClosureStatic`]. Stores into an erased field arrive wrapped, so the
/// `Erase` is stripped first; that is a change of representation and not of
/// identity.
fn held_by(func: &super::Func, value: super::ValueId) -> Held {
    let mut at = value;
    // One hop is all the lowering emits, but a loop costs nothing and does not
    // depend on that staying true.
    for _ in 0..8 {
        let op = &func.values[at.0 as usize];
        match &op.kind {
            OpKind::Erase { value, .. } => at = *value,
            OpKind::ConstUndefined | OpKind::ConstNull => return Held::Absent,
            _ => break,
        }
    }
    let op = &func.values[at.0 as usize];
    if matches!(op.kind, OpKind::ConstUndefined | OpKind::ConstNull) {
        return Held::Absent;
    }
    match &op.ty {
        HirType::Managed(ManagedType::Object(id)) if super::is_closure_type(*id) => Held::One(*id),
        _ => Held::Many,
    }
}

/// Join every store into every field, over which closure it holds.
///
/// # Why this is worth knowing
///
/// `f?.(x)` on a field emits a call through the receiver's dispatch table --
/// two dependent loads and an indirect call clang cannot see through, so the
/// callee is not inlined and the loop around it is not vectorised. Where the
/// field can only hold one closure, the call is a direct call to a named
/// function, and every one of those costs disappears.
///
/// Measured on `benchmarks/cases/optional-chain`, by patching the emitted C:
/// **87.90 us to 35.16 us**, against a C++ reference at 10.01. The residue is
/// the `double` accumulator against the reference's `int64_t`, which is a
/// different question.
///
/// # Why it is sound
///
/// For the reason the numeric domain above is sound, and it is the same
/// sentence: a field holds what was stored into it, nothing else can store into
/// it, and every store in the program is a `FieldSet` in this HIR. The
/// aliasing rule is [`shares_storage`]'s, unchanged -- a store through a
/// base-typed pointer lands in every layout sharing the prefix, so a read has
/// to see all of them.
///
/// **And an interface field with an accessor family is read wherever each
/// owner keeps it.** Before `interface_access::materialize` such a read is
/// still a `FieldGet` at the interface's offset, and an owner laid out
/// otherwise shares no storage with it there -- so the prefix join alone
/// answered with one class's closure for an object of another, and the call
/// ran the wrong body silently
/// (`tests/outcomes/an-optional-callback-read-through-an-interface-array`).
/// Such a read sees the prefix join and every row's own field; a row that is
/// not plain storage (a getter, a refusal) is any closure at all.
#[must_use]
pub fn closures(program: &Program) -> FieldClosures {
    let storage = StorageGroups::build(program);
    let layouts = &storage.layouts;
    let mut stored: FxHashMap<(usize, u32), Held> = FxHashMap::default();
    for func in &program.funcs {
        for op in &func.values {
            let OpKind::FieldSet {
                object,
                field,
                value,
            } = &op.kind
            else {
                continue;
            };
            let Some(layout) = layouts.of(&func.values[object.0 as usize].ty) else {
                continue;
            };
            let entry = stored.entry((layout, *field)).or_insert(Held::Absent);
            let one = held_by(func, *value);
            *entry = entry.join(one);
        }
    }

    let held = storage.fold(Held::Absent, |held, place| {
        held.join(stored.get(&place).copied().unwrap_or(Held::Absent))
    });
    let shared = |layout, field| {
        storage
            .of(layout, field)
            .map_or(Held::Absent, |group| held[group])
    };
    let mut through: FxHashMap<(usize, u32), Held> = FxHashMap::default();
    for family in &program.interface_access.families {
        let (Some(face), Some(field)) = (layouts.of_class(family.face), family.field) else {
            continue;
        };
        let mut held = Held::Absent;
        for owner in &family.owners {
            // An owner with no layout has no object to arrive.
            let Some(at) = layouts.of_class(*owner) else {
                continue;
            };
            let layout = &program.layouts[at];
            let row = layout
                .methods
                .get(family.getter.slot as usize)
                .and_then(Option::as_deref);
            let access = &program.interface_access;
            held = held.join(match row {
                Some(name) if access.default_bodies.contains_key(name) => Held::Absent,
                Some(name) if access.storage_bodies.contains_key(name) => layout
                    .index_of_key(&family.member)
                    .map_or(Held::Many, |own| shared(at, own)),
                // **No row is the family's default, which reads the face's own
                // positional field** (`Plan::default_for`): the owner whose
                // layout *is* the face's -- an object literal typed by the
                // interface -- has none, because its field is plain storage. So
                // it holds what was stored there. Read as "any closure" since
                // the families landed (cb684ee45), and `optional-chain`'s
                // `h.fn?.(x)`, a field only `plusOne` is ever stored into, went
                // from a direct call back to a boxed dispatch: 35 to 90 us on C,
                // 10x C++.
                None => shared(at, field),
                _ => Held::Many,
            });
        }
        let entry = through.entry((face, field)).or_insert(Held::Absent);
        *entry = entry.join(held);
    }

    let mut visible: FieldClosures = FxHashMap::default();
    for (at, layout) in program.layouts.iter().enumerate() {
        for (field, group) in storage.fields(at) {
            let mut held = held[group];
            if let Some(rows) = through.get(&(at, field)) {
                held = held.join(*rows);
            }
            if let Held::One(class) = held {
                for ty in &layout.types {
                    visible.insert((*ty, field), class);
                }
            }
        }
    }
    visible
}

/// Call a closure directly where the field it came from can hold only one.
///
/// # What this removes
///
/// A closure call is a dispatch: two dependent loads to reach
/// `descriptor->methods[slot]`, then an indirect call. The loads are the small
/// half. The large half is that no C compiler can see through the indirection,
/// so the callee is not inlined, the accumulator spills across the call, and
/// the loop around it does not vectorise -- and closure bodies are usually
/// tiny, so not inlining them is most of what they cost.
///
/// `benchmarks/cases/optional-chain` is the measurement, taken by patching the one
/// line in the emitted C rather than by argument: **87.90 us to 35.16 us**,
/// against a C++ reference at 10.01 that writes a bare function pointer. The
/// residue after this is the `double` accumulator against the reference's
/// `int64_t`, which is a different question and a different pass.
///
/// # Why a field, and how often that is the shape
///
/// Because that is where the callbacks are. Of the 50 closure call sites in
/// `stream`, `events`, `buffer` and `net`, **35 have a field receiver** -- an
/// optional handler stored on an object and called if present is what a stream
/// is made of. Six are parameters, which this cannot see and inlining can.
///
/// # Why the receiver needs no cast here
///
/// The emitted argument list already casts a managed argument to the
/// parameter's type, because a call taking a base-typed pointer is handed a
/// subclass every day. A closure's `call` takes its own class, and the
/// receiver's static type is the *signature* layout, so this is that same cast.
/// One call this pass will rewrite: where it is, what it should name, the erased
/// value its receiver was read from, the class that value can only hold, whether
/// the site used the uniform entry, and that entry's arity, result, and whether
/// it takes the call's `this` (`Program::receiving`).
///
/// Collected before anything is rewritten, because the rewrite needs `&mut` and
/// the lookup needs `&`.
type Rewrite = (
    usize,
    usize,
    String,
    Option<super::ValueId>,
    super::TypeId,
    bool,
    Option<usize>,
    (Vec<super::Param>, HirType, bool, Option<String>),
);

fn positional_uniform_entry(program: &Program, layout: usize, slot: u32) -> Option<(u32, usize)> {
    let supplied = program.supplied_call_slots.get(&slot)?;
    let target = &program.layouts[layout];
    // A positional entry pads to its width, so only a target that never
    // observes the supplied count may take it once the receiver is known.
    if supplied.spread
        || target
            .types
            .iter()
            .any(|ty| program.supplied_count_observers.contains(ty))
    {
        return None;
    }
    let name = target
        .methods
        .get(supplied.original_slot as usize)?
        .as_ref()?;
    let entry = program.funcs.iter().find(|func| &func.name == name)?;
    Some((supplied.original_slot, entry.params.len()))
}

/// The one closure class each closure call's receiver can hold, by the calling
/// function's index and the call's value: a receiver whose static type is a
/// closure class, or one read from a field that holds only one class: the
/// receivers [`devirtualize`] resolves, asked of a call before it is
/// rewritten by a pass that needs to know which bodies it can enter
/// (`stack_checks`), and without the dispatch tables, which lowering has not
/// completed when `stack_checks::can_overflow` asks it.
#[must_use]
pub fn called_closure_classes(program: &Program) -> FxHashMap<(usize, usize), super::TypeId> {
    let known = closures(program);
    let mut classes = FxHashMap::default();
    for (at, func) in program.funcs.iter().enumerate() {
        for (index, op) in func.values.iter().enumerate() {
            let OpKind::Call {
                callee: super::Callee::Closure { .. },
                args,
                ..
            } = &op.kind
            else {
                continue;
            };
            let Some(receiver) = args.first() else {
                continue;
            };
            let class = match func.values[receiver.0 as usize].ty {
                HirType::Managed(ManagedType::Object(class)) if super::is_closure_type(class) => {
                    Some(class)
                }
                _ => field_source(func, *receiver).and_then(|(object, field)| {
                    let HirType::Managed(ManagedType::Object(ty)) =
                        &func.values[object.0 as usize].ty
                    else {
                        return None;
                    };
                    known.get(&(*ty, field)).copied()
                }),
            };
            if let Some(class) = class {
                classes.insert((at, index), class);
            }
        }
    }
    classes
}

/// Every erased or slot dispatch this pass can turn into a direct call.
///
/// Separated from the rewriting because the two need the program differently --
/// this one reads it, and the other needs `&mut` -- and because "which calls can
/// be resolved" and "what resolving one costs the surrounding ops" are two
/// questions, and the second is the one with the index arithmetic in it.
fn rewrites_for(
    program: &Program,
    known: &FieldClosures,
    layouts: &LayoutIndex,
    only_supplied: bool,
) -> Vec<Rewrite> {
    let mut rewrites: Vec<Rewrite> = Vec::new();
    for (at, func) in program.funcs.iter().enumerate() {
        for (index, op) in func.values.iter().enumerate() {
            let OpKind::Call {
                callee: super::Callee::Closure { slot },
                args,
                ..
            } = &op.kind
            else {
                continue;
            };
            if only_supplied && !program.supplied_call_slots.contains_key(slot) {
                continue;
            }
            let Some(receiver) = args.first() else {
                continue;
            };
            let static_class = match func.values[receiver.0 as usize].ty {
                HirType::Managed(ManagedType::Object(class)) if super::is_closure_type(class) => {
                    Some(class)
                }
                _ => None,
            };
            let class = static_class.or_else(|| {
                field_source(func, *receiver)
                    .and_then(|(object, field)| {
                        let HirType::Managed(ManagedType::Object(ty)) =
                            &func.values[object.0 as usize].ty
                        else {
                            return None;
                        };
                        known.get(&(*ty, field))
                    })
                    .copied()
            });
            let Some(class) = class else {
                continue;
            };
            // **An erased dispatch resolves to the *written* entry, not to the
            // uniform one the call site had to name.**
            //
            // That entry exists because a site knowing only the signature cannot
            // know which body runs. This pass supplies the class -- that is its
            // whole content -- so the reason for the erasure is gone with it.
            // Naming the uniform entry here would keep an indirection and an
            // erase/unerase pair per argument for a call that is now direct, and
            // `devirtualize_closures` prices exactly that: `optional-chain` went
            // 87.98 us to 35.17 us on this pass, and `callback-field` from 35
            // counting operations to 1, because a reference cannot be borrowed
            // across a call nothing can name.
            let positional = layouts
                .of_class(class)
                .and_then(|layout| positional_uniform_entry(program, layout, *slot));
            let entry_slot = positional.map_or(*slot, |(slot, _)| slot);
            let uniform = Some(entry_slot) == program.erased_call_slot;
            let Some(read) = (if uniform {
                program.closure_slot
            } else {
                Some(entry_slot)
            }) else {
                continue;
            };
            // A closure that reads its own `this` is named by its body, which
            // takes the call's; its written `#call` passes `undefined` and would
            // drop it (`Program::receiving`). Asked of the class rather than of
            // the table, whose `#call` entry reachability has already emptied
            // where nothing in the program calls the wrapper.
            let receiving = (uniform && super::is_closure_type(class))
                .then(|| program.receiving.get(&super::lower::closure_method(class)))
                .flatten();
            let Some(name) = receiving.or_else(|| {
                layouts
                    .of_class(class)
                    .and_then(|layout| program.layouts[layout].methods.get(read as usize))
                    .and_then(Option::as_ref)
            }) else {
                continue;
            };
            // A closure whose body was refused is not in `funcs`, and a call to
            // a name nothing defines is worse than the dispatch it replaced.
            if !program.funcs.iter().any(|func| &func.name == name) {
                continue;
            }
            // The erased value the receiver was read back from, so the fresh
            // `Unerase` below reads the same thing at a narrower class.
            let erased = if static_class.is_some() {
                None
            } else if let OpKind::Unerase { value, .. } = func.values[receiver.0 as usize].kind {
                Some(value)
            } else {
                continue;
            };
            let Some(written) = program.funcs.iter().find(|known| &known.name == name) else {
                continue;
            };
            let shape = (
                written.params.clone(),
                written.return_type.clone(),
                receiving.is_some(),
                layouts
                    .of_class(class)
                    .and_then(|at| program.layouts[at].methods.get(entry_slot as usize))
                    .and_then(Clone::clone),
            );
            rewrites.push((
                at,
                index,
                name.clone(),
                erased,
                class,
                uniform,
                positional.map(|(_, width)| width),
                shape,
            ));
        }
    }

    rewrites
}

pub fn devirtualize(program: &mut Program, known: &FieldClosures) -> usize {
    devirtualize_calls(program, known, false)
}

/// Cloning can prove a concrete receiver after the first devirtualization.
/// Resolve the supplied entries that the clone's positional reader leaves.
pub(super) fn devirtualize_supplied(program: &mut Program) -> usize {
    devirtualize_calls(program, &FieldClosures::default(), true)
}

fn devirtualize_calls(program: &mut Program, known: &FieldClosures, only_supplied: bool) -> usize {
    let layouts = LayoutIndex::build(program);
    let rewrites = rewrites_for(program, known, &layouts, only_supplied);
    // The receiver's static type is the *signature* layout, and the function
    // about to be called declares its own class. C casts a pointer for free and
    // the JVM will not: `NTS4001 storing a Fn5__5 where a Closure0 is declared`
    // is what it says, and it is right to say it -- a backend should not have to
    // invent a narrowing the IR did not state.
    //
    // So the IR states it, with the operation whose whole content is exactly
    // that: an `Unerase`'s result type is the representation an erased value is
    // read back at, and this one is read back at the class the field can only
    // hold. The licence is the analysis above rather than a tag test on the
    // path, which is a stronger one.
    //
    // A **fresh** `Unerase` rather than retyping the one already there, because
    // that value has other readers. `f?.(x)` tests the receiver against null
    // first, and retyping it left `v10 == v11` comparing a `Closure1 *` against
    // a `Fn2__2 *` -- which `reconcile` then made comparable by converting both
    // to `double`, and clang answered `pointer cannot be cast to type 'double'`.
    // Four errors, in a C file no unit test reads. The example caught it and the
    // three tests over the HIR did not, because the shape they check was right.
    let mut count = 0;
    for (
        func,
        index,
        name,
        erased,
        class,
        uniform,
        positional,
        (params, returns, takes_this, uniform_name),
    ) in rewrites
    {
        if let Some(width) = positional {
            restore_positional_arguments(&mut program.funcs[func], index, width);
        }
        let origin = program.funcs[func].values[index].origin.clone();
        let result_absent = super::erased_entry_absent(program, class);
        // The receiver read back at the class, which is the cast this pass is
        // entitled to make and the reason it carries `class` at all.
        let receiver = erased.map(|value| super::Op {
            kind: OpKind::unerase(value),
            ty: HirType::Managed(super::ManagedType::Object(class)),
            origin,
        });
        if super::call_directly(
            &mut program.funcs[func],
            index,
            super::Written {
                name,
                params: &params,
                returns: &returns,
                result_absent,
                takes_this,
                uniform_name,
            },
            uniform,
            receiver,
        ) {
            count += 1;
        }
    }
    count
}

fn restore_positional_arguments(func: &mut super::Func, index: usize, width: usize) {
    let op = super::ValueId(u32::try_from(index).expect("a placed value ID"));
    let Some((block, at)) = func.blocks.iter().enumerate().find_map(|(block, body)| {
        body.ops
            .iter()
            .position(|&id| id == op)
            .map(|at| (block, at))
    }) else {
        return;
    };
    let OpKind::Call { args, .. } = &mut func.values[index].kind else {
        return;
    };
    if args.len() >= width {
        args.truncate(width);
        return;
    }
    let mut padded = std::mem::take(args);
    let undefined = super::ValueId(u32::try_from(func.values.len()).expect("a new value ID"));
    padded.resize(width, undefined);
    let origin = func.values[index].origin.clone();
    func.values.push(super::Op {
        kind: OpKind::ConstUndefined,
        ty: HirType::Erased,
        origin,
    });
    func.blocks[block].ops.insert(at, undefined);
    if let OpKind::Call { args, .. } = &mut func.values[index].kind {
        *args = padded;
    }
}

/// The `(object, field)` a value was read from, seeing through the erasure.
///
/// A field holding `T | undefined` is erased, so the read is wrapped in an
/// `Unerase` by the time anything calls it -- that is a change of
/// representation and not of provenance.
fn field_source(func: &super::Func, value: super::ValueId) -> Option<(super::ValueId, u32)> {
    let mut at = value;
    for _ in 0..8 {
        match &func.values[at.0 as usize].kind {
            OpKind::Unerase { value, .. } => at = *value,
            OpKind::FieldGet { object, field } => return Some((*object, *field)),
            _ => return None,
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;
    use crate::hir::{Layout, TypeId};

    thread_local! {
        static STORAGE_MEMBER_VISITS: Cell<usize> = const { Cell::new(0) };
    }

    pub(super) fn record_storage_member_visit() {
        STORAGE_MEMBER_VISITS.with(|visits| visits.set(visits.get() + 1));
    }

    fn layout(fields: &[(&str, HirType)]) -> Layout {
        Layout {
            types: Vec::new(),
            name: String::new(),
            fields: fields
                .iter()
                .map(|(name, ty)| Field {
                    name: (*name).to_owned().into(),
                    ty: ty.clone(),
                    written: None,
                    declared_by: None,
                    readonly: false,
                })
                .collect(),
            methods: Vec::new(),
            interfaces: Vec::new(),
            base: None,
        }
    }

    #[test]
    fn storage_groups_match_whole_prefix_equality() {
        let program = Program {
            layouts: vec![
                layout(&[
                    ("a", HirType::NUMBER),
                    ("b", HirType::NUMBER),
                    ("c", HirType::Bool),
                ]),
                layout(&[("a", HirType::NUMBER), ("b", HirType::NUMBER)]),
                layout(&[
                    ("a", HirType::NUMBER),
                    ("x", HirType::NUMBER),
                    ("c", HirType::Bool),
                ]),
                layout(&[
                    ("a", HirType::Bool),
                    ("b", HirType::NUMBER),
                    ("c", HirType::Bool),
                ]),
                layout(&[
                    ("a", HirType::NUMBER),
                    ("b", HirType::Bool),
                    ("c", HirType::Bool),
                ]),
                layout(&[]),
            ],
            ..Program::default()
        };
        let storage = StorageGroups::build(&program);
        assert_eq!(storage.of(0, 1), storage.of(1, 1));
        assert_ne!(storage.of(0, 2), storage.of(2, 2));
        assert_ne!(storage.of(0, 0), storage.of(3, 0));
        assert_eq!(storage.of(0, 0), storage.of(4, 0));
        assert_ne!(storage.of(0, 2), storage.of(4, 2));
        assert_eq!(storage.of(1, 2), None);
        assert_eq!(storage.of(5, 0), None);
        for (one, layout) in program.layouts.iter().enumerate() {
            for (other, candidate) in program.layouts.iter().enumerate() {
                for field in 0..3 {
                    let same_group = storage
                        .of(one, field)
                        .zip(storage.of(other, field))
                        .is_some_and(|(left, right)| left == right);
                    assert_eq!(
                        same_group,
                        shares_storage(layout, candidate, field),
                        "layout {one} and layout {other}, field {field}"
                    );
                }
            }
        }
    }

    #[test]
    fn field_analysis_visits_storage_members_linearly() {
        let visits = |count| {
            let program = Program {
                layouts: (0..count)
                    .map(|index| {
                        let mut layout = layout(&[("a", HirType::NUMBER), ("b", HirType::Bool)]);
                        layout.types.push(TypeId(index));
                        layout
                    })
                    .collect(),
                ..Program::default()
            };
            let storage = StorageGroups::build(&program);
            STORAGE_MEMBER_VISITS.with(|visits| visits.set(0));
            let facts = analyze(&storage, &[], &FxHashSet::default());
            assert_eq!(facts.len(), program.layouts.len());
            assert!((0..count).all(|index| facts[&(TypeId(index), 0)] == Facts::constant(0.0)));
            STORAGE_MEMBER_VISITS.with(|visits| visits.replace(0))
        };
        let small = visits(128);
        let large = visits(256);
        assert!(
            large > small && large <= 2 * small,
            "doubling layouts increased field visits from {small} to {large}"
        );
    }
}
