//! Which function counts a value, decided once for every backend.
//!
//! A `Retain` or `Release` is abstract in the HIR; what it calls depends on
//! the type of what it counts. A managed object goes to the runtime's
//! `nts_retain`, a tagged value to `nts_value_retain`, and a handle into a
//! foreign object system to that system's own pair (`objc_retain`). A C
//! handle is counted by nothing: the program never owns one, so a count on
//! it is a compiler bug, and refusing it here is the only thing that stops
//! `nts_retain((NtsHeader *)handle)` compiling and corrupting the object.

use nts_core::hir::native::{Counting, Family};
use nts_core::hir::{Absent, HirType, Licence, ManagedType, OpKind, Program};
use rustc_hash::FxHashSet;

// Equality is the complete producer carrier, including NULL behavior. The
// test observer charges real comparisons, whether made by the index or by an
// accidentally restored linear scan of the first-seen vector.
#[derive(Clone, Copy)]
struct Pair(Counting);

impl std::hash::Hash for Pair {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        std::hash::Hash::hash(&self.0, state);
    }
}

impl PartialEq for Pair {
    fn eq(&self, other: &Self) -> bool {
        #[cfg(test)]
        PAIR_COMPARISONS.with(|count| count.set(count.get() + 1));
        self.0 == other.0
    }
}
impl Eq for Pair {}

#[cfg(test)]
thread_local! { static PAIR_COMPARISONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }

/// The runtime function that takes a `Suspend`'s state and the count it gives.
///
/// Waiting on no promise, the state goes to the microtask queue, which is
/// outside every cycle. A frame suspended on a promise gives its own count to
/// that promise's reaction and holds the promise, so the move can close a cycle
/// and the runtime offers the frame to the collector. A shared state's count was
/// taken for this one job, and the function that made the state releases its own
/// afterwards, which offers it.
#[must_use]
pub const fn suspension_helper(waits: bool, shared: bool) -> &'static str {
    match (waits, shared) {
        (false, _) => "nts_enqueue_microtask",
        (true, false) => "nts_promise_suspend",
        (true, true) => "nts_promise_subscribe",
    }
}

/// What a `Retain`/`Release` of a value of some type calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Counter {
    /// `nts_retain`/`nts_release`, on the object's header.
    Runtime,
    /// `nts_value_retain`/`nts_value_release`, which read the tag.
    Tagged,
    /// A foreign object system's own pair.
    Foreign(Counting),
}

/// The counter for a value of `ty`, or why none applies.
///
/// # Errors
///
/// A type nothing counts: a C handle, or a scalar. The reference-counting
/// pass never emits either, so reaching this is a compiler bug, reported
/// rather than printed as a call on the wrong object.
pub fn counter(ty: &HirType) -> Result<Counter, &'static str> {
    if ty.is_managed() {
        return Ok(Counter::Runtime);
    }
    if let Some(counting) = ty.counting() {
        return Ok(Counter::Foreign(counting));
    }
    match ty {
        HirType::Erased => Ok(Counter::Tagged),
        HirType::Managed(_) => Ok(Counter::Runtime),
        HirType::NativePointer(_) => {
            Err("a retain or release of a C handle, which the program does not count")
        }
        _ => Err("a retain or release of a value with no count"),
    }
}

/// What an array's elements are, as `nts_runtime.h` numbers `NTS_ARRAY_*`, for
/// a backend that writes descriptors as numbers. Zero is `NTS_ARRAY_UNKNOWN`,
/// which the runtime refuses to read rather than guess. The C backend spells the
/// same answer by name from the element's C type, and a test there holds the
/// two together.
#[must_use]
pub fn array_element(ty: &HirType) -> u32 {
    if ty.is_managed() {
        return 1;
    }
    match ty {
        HirType::Managed(_) => 1,
        HirType::Erased => 2,
        HirType::Float { .. } => 3,
        HirType::Int { signed: true, .. } => 4,
        HirType::Int { signed: false, .. } => 5,
        HirType::Bool => 6,
        HirType::BigInt => 8,
        counted if counted_element(counted).is_some() => ARRAY_FOREIGN,
        _ => 0,
    }
}

/// What the slots of an array are checked to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Slots {
    /// `NTS_ARRAY_*`.
    pub element: u32,
    /// A slot's bytes.
    pub size: u32,
    /// Which references they hold, as the tag of `hir::erased_arrays::family`,
    /// with [`HOLDS_NULLS`] where a null slot is `null`, and zero for no
    /// reference. What becomes of an array of no kind yet is here too
    /// ([`FILLS`], [`COPIES`]).
    pub holds: u32,
    /// Ask the header for a family even when no element has been written.
    pub recorded_family: bool,
}

/// `NTS_HOLDS_NULLS`.
const HOLDS_NULLS: u32 = 0x100;
/// `NTS_SLOTS_FILL`: an array of no kind yet becomes this one.
const FILLS: u32 = 0x400;
/// `NTS_SLOTS_COPY`: an empty array of this kind is answered in place of one
/// of no kind yet.
const COPIES: u32 = 0x800;
/// `NtsValue.ANY_SLOTS`.
const ANY_SLOTS: u32 = 0x200;

/// What an [`OpKind::Unerase`] checks the slots of the array it reads to be, or
/// `None` where the kind that arrives is proved (`hir::erased_arrays`). The one
/// place the three backends ask.
#[must_use]
pub fn checked_slots(kind: &OpKind, ty: &HirType) -> Option<Slots> {
    let OpKind::Unerase { licence, slots, .. } = kind else {
        return None;
    };
    let unset = match licence {
        Licence::Slots | Licence::FamilySlots => 0,
        Licence::Fills => FILLS,
        Licence::Copies => COPIES,
        _ => return None,
    };
    let mut checked = slots_of(ty, *slots)?;
    checked.holds |= unset;
    checked.recorded_family = *licence == Licence::FamilySlots;
    Some(checked)
}

/// The slots of an array of `ty`, where a null one is `null`.
fn slots_of(ty: &HirType, null: Absent) -> Option<Slots> {
    let HirType::Managed(ManagedType::Array(element)) = ty else {
        return None;
    };
    let size = nts_core::hir::layout::shape_of(element)?.size;
    let holds = match &**element {
        HirType::Managed(managed) => {
            let nulls = if null == Absent::Null { HOLDS_NULLS } else { 0 };
            nts_core::hir::erased_arrays::family(managed) | nulls
        }
        _ => 0,
    };
    Some(Slots {
        element: array_element(element),
        size,
        holds,
        recorded_family: false,
    })
}

/// What a backend that holds arrays of unlike slots in unlike classes checks:
/// [`checked_slots`], and the class alone of an array whose slots nothing reads
/// ([`Licence::Class`]).
#[must_use]
pub fn checked_class(kind: &OpKind, ty: &HirType) -> Option<Slots> {
    let OpKind::Unerase { licence, .. } = kind else {
        return None;
    };
    if *licence != Licence::Class {
        return checked_slots(kind, ty);
    }
    let mut slots = slots_of(ty, Absent::Impossible)?;
    slots.holds |= ANY_SLOTS;
    Some(slots)
}

/// `NTS_ARRAY_FOREIGN`: a counted foreign object per slot.
pub const ARRAY_FOREIGN: u32 = 7;

/// The name of the `NtsFamilyOps` a backend emits for `counting`, which every
/// slot holding one of its objects points at: one derivation, since the
/// struct and each reference to it are written by different functions.
#[must_use]
pub fn ops_name(counting: &Counting) -> String {
    format!("__nts_family_ops_{}", counting.retain)
}

/// The families whose objects the runtime holds for the program -- in a
/// field it frees, or as an array's elements -- so the families a backend
/// emits an `NtsFamilyOps` for: exactly the ones something points at, since an
/// unused `static const` is an error under `-Wall -Werror`.
#[must_use]
pub fn held(program: &Program) -> Vec<Counting> {
    let mut found: Vec<Counting> = Vec::new();
    for field in program.layouts.iter().flat_map(|layout| &layout.fields) {
        if let Some(counting) = field.ty.counting()
            && !found.contains(&counting)
        {
            found.push(counting);
        }
    }
    for (counting, _) in array_families(program) {
        if !found.contains(&counting) {
            found.push(counting);
        }
    }
    found
}

/// The families some array of the program holds objects of
/// (`NTS_ARRAY_FOREIGN`), each of which gets one descriptor: how each counts,
/// and which family it is, which the collector asks for holders.
#[must_use]
pub fn array_families(program: &Program) -> Vec<(Counting, Family)> {
    let mut found: Vec<(Counting, Family)> = Vec::new();
    for op in program.funcs.iter().flat_map(|func| &func.values) {
        if let HirType::Managed(nts_core::hir::ManagedType::Array(element)) = &op.ty
            && let Some(counting) = counted_element(element)
            && let Some(family) = element.counted_family()
            && !found.iter().any(|(known, _)| *known == counting)
        {
            found.push((counting, family));
        }
    }
    found.sort_by_key(|(counting, _)| counting.retain);
    found
}

/// The family of an array element that is a counted foreign object: one the
/// array owns a count of. `None` for a managed element, which the runtime
/// counts itself, and for everything else.
#[must_use]
pub fn counted_element(element: &HirType) -> Option<Counting> {
    if matches!(element, HirType::Managed(_)) {
        None
    } else {
        element.counting()
    }
}

/// The descriptor of an array of `counting`'s objects, one per family: it
/// names the family's `NtsFamilyOps` through its one foreign slot.
#[must_use]
pub fn array_descriptor_name(counting: &Counting) -> String {
    format!("__nts_desc_foreign_{}", counting.retain)
}

/// Every foreign pair the program calls, in a stable order, so each backend
/// declares exactly the functions it will call: from its `Retain`/`Release`
/// ops, and from the fields and array elements a descriptor counts.
#[must_use]
pub fn foreign(program: &Program) -> Vec<Counting> {
    foreign_with(program, std::iter::empty())
}

/// Include counts emitted by a backend-owned physical adapter, using that
/// adapter's published counter fact rather than scanning its generated text.
#[must_use]
pub fn foreign_with(
    program: &Program,
    additional: impl IntoIterator<Item = Counting>,
) -> Vec<Counting> {
    foreign_observed(program, additional, &mut || {})
}

fn foreign_observed(
    program: &Program,
    additional: impl IntoIterator<Item = Counting>,
    visit: &mut impl FnMut(),
) -> Vec<Counting> {
    let mut found: Vec<Pair> = Vec::new();
    let mut seen = FxHashSet::default();
    let mut insert = |counting| {
        visit();
        let pair = Pair(counting);
        if seen.insert(pair) {
            found.push(pair);
        }
    };
    for field in program.layouts.iter().flat_map(|layout| &layout.fields) {
        if let Some(counting) = field.ty.counting() {
            insert(counting);
        }
    }
    for (counting, _) in array_families(program) {
        insert(counting);
    }
    for func in &program.funcs {
        for op in &func.values {
            if let OpKind::Retain(object) | OpKind::Release(object) = op.kind
                && let Ok(Counter::Foreign(counting)) = counter(&func.values[object.0 as usize].ty)
            {
                insert(counting);
            }
        }
    }
    for counting in additional {
        insert(counting);
    }
    found.sort_by_key(|pair| pair.0.retain);
    found.into_iter().map(|pair| pair.0).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adapter_counter_construction_is_linear_and_preserves_complete_pairs() {
        for n in [16, 64, 256] {
            let pairs: Vec<_> = (0..n)
                .map(|at| Counting {
                    retain: Box::leak(format!("retain_{at:03}").into_boxed_str()),
                    release: Box::leak(format!("release_{at:03}").into_boxed_str()),
                    null_safe: at % 2 == 0,
                })
                .collect();
            PAIR_COMPARISONS.with(|count| count.set(0));
            let mut visits = 0;
            let found = foreign_observed(
                &Program::default(),
                pairs.iter().chain(&pairs).copied(),
                &mut || visits += 1,
            );
            let comparisons = PAIR_COMPARISONS.with(std::cell::Cell::get);
            assert_eq!(visits, 2 * n);
            assert_eq!(found, pairs);
            assert!(comparisons <= 4 * n, "n={n} comparisons={comparisons}");
            eprintln!("FOREIGN_COUNTER_WORK n={n} insertions={visits} comparisons={comparisons}");
        }
        let original = Counting {
            retain: "same",
            release: "drop_a",
            null_safe: true,
        };
        let variants = [
            original,
            Counting {
                release: "drop_b",
                ..original
            },
            Counting {
                null_safe: false,
                ..original
            },
        ];
        assert_eq!(
            foreign_with(&Program::default(), variants.into_iter().chain(variants)),
            variants
        );
    }
}
