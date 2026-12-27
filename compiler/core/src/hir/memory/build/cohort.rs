//! The cohort proof: which allocation sites of one loop iteration make
//! objects that all die together, so that one region per iteration holds
//! them and one reset frees them (`memory::cohort`, `regions::place_cohorts`).
//!
//! It reads the graph, lifetimes and collector roots frame placement solved,
//! and recomputes none of them. A site joins a cohort only with a witness for
//! each way one of its objects could outlive the iteration or keep memory
//! the heap would have freed; every other site keeps its heap home with the
//! obstacle that stopped it:
//!
//! | Route out of the iteration | Where it is refused |
//! |---|---|
//! | returned, stored in a global or a binding, raised, handed to the runtime (a callback, a promise, a weak target) | the frame bound: only `RepeatedInstances` and `StorageBoundUnproved` may stand between the site and its frame |
//! | collector walks it | no collector root reaches it |
//! | stored in an object the iteration did not make | every slot holding a member belongs to a member |
//! | holds an object the iteration did not make | every slot of a member holds members or immortals |
//! | carried to the next iteration or past the loop in a value | no value naming a member is live into the block each iteration opens; holds dominate |
//! | named by a value reference counting may release late | each value naming a member is a member, or a field or element load out of one |
//! | suspended in an await or a yield | its function never suspends |
//! | dropped or overwritten before the iteration ends | each fresh instance is guaranteed a store into a fresh holder on its way to one batch array; the array is live at the common frontier |
//! | an array shrunk, overwritten or grown on the heap | every operation on a member array is a read, a length or a member append naming the allocation itself, every member append grows a member array, and no other function names it |

use std::collections::{BTreeMap, BTreeSet};

use rustc_hash::FxHashSet;

use crate::hir::memory::cohort::{Cohort, Member, Plan, Witness};
use crate::hir::{BlockId, Callee, Func, Memory, OpKind, ValueId, loops, regions, runtime, verify};

use super::super::events::{Origin, Store};
use super::super::outcomes::Fences;
use super::{Bound, Builder, Object, Reason, Slot, Storage, roots};

/// Whether `name` appends one element, growing by doubling: the appends a
/// member array may take, each of which then grows it in the region
/// (`regions::REGION_APPENDS`).
fn appends(name: &str) -> bool {
    regions::REGION_APPENDS
        .iter()
        .any(|(heap, _)| *heap == name)
}

/// One site over all its contexts: its function, operation and storage.
type Key = (usize, ValueId, Storage);

/// What the proof publishes: the plan, and for each allocation row the
/// witness of its selected site or why a considered one stays on the heap.
pub(super) struct Cohorts {
    pub plan: Plan,
    pub verdicts: Vec<Option<Result<Witness, String>>>,
}

/// The proof's work, bounded by what the graph's budget has left. Running
/// out selects nothing: the heap is always sound.
struct Budget {
    left: usize,
    used: usize,
}

impl Budget {
    fn take(&mut self, units: usize) -> Result<(), String> {
        if units > self.left {
            self.left = 0;
            return Err("the cohort proof ran out of its work budget".to_owned());
        }
        self.left -= units;
        self.used += units;
        Ok(())
    }
}

/// Facts the proof indexes once from the solved graph.
struct Index<'a> {
    /// Each object's holders: the slot owners whose slot may hold it.
    held_in: BTreeMap<Object, Vec<(Object, Slot)>>,
    /// The stores that may write each object, as indices into the graph's.
    stored: BTreeMap<Object, Vec<usize>>,
    /// The site of each row.
    key_of: Vec<Key>,
    /// Exceptional outcomes from the same solve that supplies the lifetimes.
    fences: &'a Fences,
}

/// One function's view: where each operation is.
struct Places {
    /// Block and position of each operation.
    at: BTreeMap<ValueId, (BlockId, usize)>,
    /// The operations reading each value.
    uses: BTreeMap<ValueId, Vec<ValueId>>,
    /// Values read by terminators cannot be block-local borrows.
    terminator_reads: BTreeSet<ValueId>,
}

impl Places {
    fn of(func: &Func) -> Self {
        let mut at = BTreeMap::new();
        let mut uses: BTreeMap<ValueId, Vec<ValueId>> = BTreeMap::new();
        let mut terminator_reads = BTreeSet::new();
        for (index, block) in func.blocks.iter().enumerate() {
            let here = BlockId(u32::try_from(index).unwrap_or(u32::MAX));
            terminator_reads.extend(crate::hir::operands_of_terminator(&block.terminator));
            for (position, op) in block.ops.iter().enumerate() {
                at.insert(*op, (here, position));
                for operand in verify::operands(&func.value(*op).kind) {
                    uses.entry(operand).or_default().push(*op);
                }
            }
        }
        Self {
            at,
            uses,
            terminator_reads,
        }
    }
}

/// A selected member's retention witness, or why it has none.
enum Retention {
    Once,
    Backing {
        array: Key,
        repeated: bool,
    },
    Held {
        holders: BTreeSet<Key>,
        witness: String,
    },
}

impl Builder<'_> {
    /// Prove the cohorts of every function under reference counting.
    pub(super) fn cohorts(
        &mut self,
        provider: Memory,
        fences: &Fences,
        bounds: &[Bound],
        reasons: &[BTreeSet<Reason>],
        held: &[Option<roots::Held>],
        objects: &[Vec<Object>],
    ) -> Cohorts {
        let mut verdicts = vec![None; self.allocations.len()];
        let mut plan = Plan::default();
        if provider != Memory::ReferenceCounting || self.graph.failure.is_some() {
            return Cohorts { plan, verdicts };
        }
        let mut budget = Budget {
            left: self.graph.work_limit.saturating_sub(self.graph.work),
            used: 0,
        };
        let mut sites: BTreeMap<Key, Vec<usize>> = BTreeMap::new();
        let mut key_of = Vec::with_capacity(self.allocations.len());
        for (row, allocation) in self.allocations.iter().enumerate() {
            let key = (
                self.contexts[allocation.context].function,
                ValueId(allocation.id.value),
                allocation.id.storage,
            );
            key_of.push(key);
            sites.entry(key).or_default().push(row);
        }
        // Only a site whose frame proof failed for its repetition or its
        // storage bound alone is considered; any other obstacle is a route
        // out of the frame, and so out of any iteration.
        let considered: BTreeMap<Key, Vec<usize>> = sites
            .into_iter()
            .filter(|(_, rows)| {
                rows.iter().all(|&row| {
                    !reasons[row].is_empty()
                        && reasons[row].iter().all(|reason| {
                            matches!(
                                reason,
                                Reason::RepeatedInstances | Reason::StorageBoundUnproved
                            )
                        })
                })
            })
            .collect();
        if considered.is_empty() {
            return Cohorts { plan, verdicts };
        }
        let outcome = self.index(&mut budget, key_of, fences).and_then(|index| {
            let mut by_function: BTreeMap<usize, BTreeMap<Key, Vec<usize>>> = BTreeMap::new();
            for (key, rows) in &considered {
                by_function
                    .entry(key.0)
                    .or_default()
                    .insert(*key, rows.clone());
            }
            let mut found = Vec::new();
            let mut site_verdicts: BTreeMap<Key, Result<Witness, String>> = BTreeMap::new();
            for (function, sites) in by_function {
                self.function_cohorts(
                    &mut budget,
                    &index,
                    function,
                    &sites,
                    bounds,
                    held,
                    objects,
                    &mut found,
                    &mut site_verdicts,
                )?;
            }
            Ok((found, site_verdicts))
        });
        self.graph.work += budget.used;
        match outcome {
            Ok((found, site_verdicts)) => {
                plan.cohorts = found;
                for (key, verdict) in site_verdicts {
                    for &row in &considered[&key] {
                        verdicts[row] = Some(verdict.clone());
                    }
                }
            }
            Err(why) => {
                for rows in considered.values() {
                    for &row in rows {
                        verdicts[row] = Some(Err(why.clone()));
                    }
                }
            }
        }
        Cohorts { plan, verdicts }
    }

    fn index<'a>(
        &self,
        budget: &mut Budget,
        key_of: Vec<Key>,
        fences: &'a Fences,
    ) -> Result<Index<'a>, String> {
        if fences.len() != self.program.funcs.len() {
            return Err("the cohort proof has no complete exceptional outcomes".to_owned());
        }
        let mut held_in: BTreeMap<Object, Vec<(Object, Slot)>> = BTreeMap::new();
        for ((owner, slot), node) in &self.graph.slots {
            let contents = &self.graph.values[*node].objects;
            budget.take(1 + contents.len())?;
            for &object in contents {
                held_in
                    .entry(object)
                    .or_default()
                    .push((*owner, slot.clone()));
            }
        }
        let mut stored: BTreeMap<Object, Vec<usize>> = BTreeMap::new();
        for (at, store) in self.graph.stores.iter().enumerate() {
            let contents = &self.graph.values[store.version].objects;
            budget.take(1 + contents.len())?;
            for &object in contents {
                stored.entry(object).or_default().push(at);
            }
        }
        Ok(Index {
            held_in,
            stored,
            key_of,
            fences,
        })
    }

    /// Why a site can never join a cohort, whatever else joins it.
    fn site_obstacle(
        &self,
        key: Key,
        rows: &[usize],
        bounds: &[Bound],
        held: &[Option<roots::Held>],
        objects: &[Vec<Object>],
    ) -> Option<String> {
        let func = &self.program.funcs[key.0];
        let op = func.value(key.1);
        let allowed = match key.2 {
            Storage::Object => matches!(op.kind, OpKind::ObjectNew { .. }),
            Storage::Array => matches!(op.kind, OpKind::ArrayNew { .. }),
            Storage::CallStorage => {
                rows.iter().all(|&row| self.allocations[row].backing)
                    && matches!(&op.kind, OpKind::Call { callee: Callee::External(name), .. }
                        if appends(name))
            }
            Storage::String | Storage::Native | Storage::CallResult => false,
        };
        if !allowed {
            return Some(format!("a {} is not a cohort member", key.2.name()));
        }
        if func.async_result.is_some() || func.frame.is_some() {
            return Some(
                "its function may suspend, and a suspended iteration never resets".to_owned(),
            );
        }
        for &row in rows {
            let allocation = &self.allocations[row];
            let context = &self.contexts[allocation.context];
            if allocation.fallback || context.fallback {
                return Some(format!("{} merges calling contexts", context.key));
            }
            if context.effects.suspension {
                return Some(format!("{} may suspend", context.key));
            }
            if held[row].is_some() {
                return Some("the collector can walk it".to_owned());
            }
            for &object in &objects[row] {
                if self.graph.is_widened(object) {
                    return Some(format!("{} is widened", self.graph.label(object)));
                }
                if bounds[object] != Bound::Frame(allocation.context) {
                    return Some(format!("{} outlives its frame", self.graph.label(object)));
                }
            }
        }
        None
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one function's share of the proof over the solved tables"
    )]
    fn function_cohorts(
        &self,
        budget: &mut Budget,
        index: &Index<'_>,
        function: usize,
        sites: &BTreeMap<Key, Vec<usize>>,
        bounds: &[Bound],
        held: &[Option<roots::Held>],
        objects: &[Vec<Object>],
        found: &mut Vec<Cohort>,
        verdicts: &mut BTreeMap<Key, Result<Witness, String>>,
    ) -> Result<(), String> {
        let func = &self.program.funcs[function];
        budget.take(func.values.len() + func.blocks.len())?;
        let mut eligible = BTreeMap::new();
        for (key, rows) in sites {
            match self.site_obstacle(*key, rows, bounds, held, objects) {
                Some(why) => {
                    verdicts.insert(*key, Err(why));
                }
                None => {
                    eligible.insert(*key, rows.as_slice());
                }
            }
        }
        if eligible.is_empty() {
            return Ok(());
        }
        let places = Places::of(func);
        let flow = match regions::Flow::of(func) {
            Ok(flow) => flow,
            Err(failure) => {
                for key in eligible.keys() {
                    verdicts.insert(*key, Err(format!("no liveness: {failure:?}")));
                }
                return Ok(());
            }
        };
        let natural = loops::natural_loops(func);
        budget.take(natural.len() * func.blocks.len())?;
        let mut claimed = BTreeSet::new();
        // Innermost first: a site an inner iteration proves is freed there,
        // sooner than any outer one could.
        for natural in natural.iter().rev() {
            let candidates: BTreeMap<Key, &[usize]> = eligible
                .iter()
                .filter(|(key, _)| {
                    !claimed.contains(*key)
                        && places.at.get(&key.1).is_some_and(|&(block, _)| {
                            block != natural.header && natural.members.contains(&block)
                        })
                })
                .map(|(key, rows)| (*key, *rows))
                .collect();
            if candidates.is_empty() {
                continue;
            }
            let Some(open) = opening(func, natural) else {
                for key in candidates.keys() {
                    verdicts.insert(
                        *key,
                        Err(format!(
                            "loop b{} has no one block each iteration enters",
                            natural.header.0
                        )),
                    );
                }
                continue;
            };
            let proved = self.loop_cohort(
                budget,
                index,
                func,
                function,
                &places,
                &flow,
                natural.header,
                open,
                candidates,
                objects,
            )?;
            for (key, verdict) in proved.verdicts {
                if verdict.is_ok() {
                    claimed.insert(key);
                }
                verdicts.insert(key, verdict);
            }
            found.extend(proved.cohort);
        }
        Ok(())
    }

    #[expect(
        clippy::too_many_arguments,
        clippy::too_many_lines,
        reason = "the fixpoint over one loop's candidates, each obligation in turn"
    )]
    fn loop_cohort(
        &self,
        budget: &mut Budget,
        index: &Index<'_>,
        func: &Func,
        function: usize,
        places: &Places,
        flow: &regions::Flow,
        header: BlockId,
        open: BlockId,
        candidates: BTreeMap<Key, &[usize]>,
        objects: &[Vec<Object>],
    ) -> Result<LoopCohort, String> {
        let owner = format!("{}:b{} iteration", func.name, header.0);
        let contexts: Vec<usize> = (0..self.contexts.len())
            .filter(|&at| self.contexts[at].function == function)
            .collect();
        let mut members = candidates;
        let mut rejected: BTreeMap<Key, String> = BTreeMap::new();
        loop {
            let member_objects: FxHashSet<Object> = members
                .values()
                .flat_map(|rows| rows.iter().flat_map(|&row| objects[row].iter().copied()))
                .collect();
            let object_key = |object: Object| {
                self.graph.objects[object]
                    .site
                    .map(|row| index.key_of[row])
                    .filter(|key| members.contains_key(key))
            };
            let mut removed: BTreeMap<Key, String> = BTreeMap::new();
            let mut retained: BTreeMap<Key, Retention> = BTreeMap::new();
            for (&key, rows) in &members {
                let mine: Vec<Object> = rows
                    .iter()
                    .flat_map(|&row| objects[row].iter().copied())
                    .collect();
                if let Err(why) = self.edges(budget, index, &mine, &member_objects)? {
                    removed.insert(key, why);
                    continue;
                }
                if key.2 == Storage::CallStorage
                    && let Some(why) = Self::grown_array(func, key, &members)
                {
                    removed.insert(key, why);
                    continue;
                }
                if key.2 == Storage::Array
                    && let Some(why) = self.array_uses(
                        budget, function, func, places, &contexts, key.1, &mine, &members,
                    )?
                {
                    removed.insert(key, why);
                    continue;
                }
                match self.retention(
                    budget,
                    index,
                    func,
                    places,
                    key,
                    rows,
                    &mine,
                    header,
                    &object_key,
                )? {
                    Ok(retention) => {
                        retained.insert(key, retention);
                    }
                    Err(why) => {
                        removed.insert(key, why);
                    }
                }
            }
            let mut read = BTreeSet::new();
            if removed.is_empty() {
                // Every value that may name a member, in each context of the
                // function, and what kind of name it is.
                for &context in &contexts {
                    for (&value, &node) in &self.contexts[context].values {
                        let named = &self.graph.values[node].objects;
                        budget.take(1 + named.len())?;
                        if named.iter().any(|object| member_objects.contains(object)) {
                            read.insert(value);
                        }
                    }
                }
                for &value in &read {
                    let fine = match &func.value(value).kind {
                        OpKind::ObjectNew { .. } | OpKind::ArrayNew { .. } => {
                            members.keys().any(|key| key.1 == value)
                        }
                        OpKind::FieldGet { object, .. } => read.contains(object),
                        OpKind::ArrayGet { array, .. } => read.contains(array),
                        _ => false,
                    };
                    let live = flow.live_on_entry(func, open.0 as usize, &[value]);
                    if fine && !live {
                        continue;
                    }
                    let why = if live {
                        format!("%{} may carry it into the next iteration", value.0)
                    } else {
                        format!(
                            "%{} may name it, and is neither a member nor a load out of one",
                            value.0
                        )
                    };
                    for &context in &contexts {
                        let Some(&node) = self.contexts[context].values.get(&value) else {
                            continue;
                        };
                        for &object in &self.graph.values[node].objects {
                            if let Some(key) = object_key(object) {
                                removed.entry(key).or_insert_with(|| why.clone());
                            }
                        }
                    }
                }
            }
            if removed.is_empty() {
                if members.is_empty() {
                    return Ok(LoopCohort {
                        cohort: None,
                        verdicts: rejected
                            .into_iter()
                            .map(|(key, why)| (key, Err(why)))
                            .collect(),
                    });
                }
                if !retained.values().any(|retention| {
                    matches!(
                        retention,
                        Retention::Held { .. } | Retention::Backing { repeated: true, .. }
                    )
                }) {
                    return Ok(LoopCohort::refused(
                        &members,
                        rejected,
                        "no repeated member: a region would cost more than the heap",
                    ));
                }
                let read: Vec<ValueId> = read.into_iter().collect();
                let holds = match flow.holds_from(open.0 as usize, &read) {
                    Ok(holds) => holds,
                    Err(why) => return Ok(LoopCohort::refused(&members, rejected, why)),
                };
                let anchor = match batch_array(budget, &retained)? {
                    Ok(array) => array,
                    Err(why) => return Ok(LoopCohort::refused(&members, rejected, why)),
                };
                if !flow
                    .holds_from(open.0 as usize, &[anchor])
                    .is_ok_and(|frontier| frontier == holds)
                {
                    return Ok(LoopCohort::refused(
                        &members,
                        rejected,
                        "the batch array and its members have different last-use frontiers",
                    ));
                }
                for &value in &read {
                    if matches!(
                        func.value(value).kind,
                        OpKind::FieldGet { .. } | OpKind::ArrayGet { .. }
                    ) && !local_read(budget, places, func, value)?
                    {
                        return Ok(LoopCohort::refused(
                            &members,
                            rejected,
                            "a member load can outlive its block-local borrow of the batch array",
                        ));
                    }
                }
                let mut verdicts: BTreeMap<Key, Result<Witness, String>> = rejected
                    .into_iter()
                    .map(|(key, why)| (key, Err(why)))
                    .collect();
                let mut selected = Vec::new();
                for (key, retention) in retained {
                    selected.push(Member {
                        value: key.1,
                        storage: key.2,
                    });
                    verdicts.insert(
                        key,
                        Ok(Witness {
                            owner: owner.clone(),
                            lifetime: format!(
                                "bound to its frame; no value naming it is live into b{}",
                                open.0
                            ),
                            retention: match retention {
                                Retention::Once if key.2 == Storage::Array => {
                                    "one append-only batch array, live to the common frontier".to_owned()
                                }
                                Retention::Once => "one fixed-layout body per iteration".to_owned(),
                                Retention::Backing { array, .. } => format!(
                                    "growth of %{} doubles in the region; abandoned backing is less than final backing",
                                    array.1.0
                                ),
                                Retention::Held { witness, .. } => format!(
                                    "{witness}; every instance reaches batch array %{} until the common frontier",
                                    anchor.0
                                ),
                            },
                            runtime: "holds and is held by cohort objects only; no collector root"
                                .to_owned(),
                        }),
                    );
                }
                selected.sort_by_key(|member| member.value);
                selected.dedup_by_key(|member| member.value);
                return Ok(LoopCohort {
                    cohort: Some(Cohort {
                        function,
                        header,
                        open,
                        members: selected,
                        read,
                        holds,
                    }),
                    verdicts,
                });
            }
            for (key, why) in removed {
                members.remove(&key);
                rejected.insert(key, why);
            }
        }
    }

    /// Every slot of a member holds members or immortals, and every slot
    /// holding one belongs to a member.
    fn edges(
        &self,
        budget: &mut Budget,
        index: &Index<'_>,
        mine: &[Object],
        members: &FxHashSet<Object>,
    ) -> Result<Result<(), String>, String> {
        for &object in mine {
            let class = self.graph.representative(object);
            for ((_, slot), node) in self
                .graph
                .slots
                .range((class, Slot::Field(String::new()))..(class + 1, Slot::Field(String::new())))
            {
                let contents = &self.graph.values[*node].objects;
                budget.take(1 + contents.len())?;
                if let Some(&outside) = contents
                    .iter()
                    .find(|&&held| !members.contains(&held) && Some(held) != self.immortal)
                {
                    return Ok(Err(format!(
                        "its {slot:?} may hold {}, made outside the cohort",
                        self.graph.label(outside)
                    )));
                }
            }
            for (owner, slot) in index.held_in.get(&object).into_iter().flatten() {
                let class = self.graph.class_members(self.graph.representative(*owner));
                budget.take(1 + class.len())?;
                if let Some(&outside) = class.iter().find(|&&holder| !members.contains(&holder)) {
                    return Ok(Err(format!(
                        "{slot:?} of {} may hold it, outside the cohort",
                        self.graph.label(outside)
                    )));
                }
            }
        }
        Ok(Ok(()))
    }

    /// Why a member append may not grow its array in the region: the array
    /// it names must be a member allocation, named as that allocation itself,
    /// for the append to name the same home (`regions::name_region_appends`).
    fn grown_array(func: &Func, key: Key, members: &BTreeMap<Key, &[usize]>) -> Option<String> {
        let OpKind::Call { args, .. } = &func.value(key.1).kind else {
            return Some("an append is a call".to_owned());
        };
        let array = *args.first()?;
        (!members.contains_key(&(key.0, array, Storage::Array)))
            .then(|| format!("%{} is not a member allocation named as itself", array.0))
    }

    /// A member array is only read, measured and appended to by a member
    /// append that names the allocation itself: nothing shrinks or overwrites
    /// it, which would leave dead elements in the region, and nothing grows it
    /// on the heap, which would free a region block. No other function names
    /// it.
    #[expect(
        clippy::too_many_arguments,
        reason = "one array's uses over the function's contexts"
    )]
    fn array_uses(
        &self,
        budget: &mut Budget,
        function: usize,
        func: &Func,
        places: &Places,
        contexts: &[usize],
        allocation: ValueId,
        mine: &[Object],
        members: &BTreeMap<Key, &[usize]>,
    ) -> Result<Option<String>, String> {
        let mut named = BTreeSet::new();
        for (at, context) in self.contexts.iter().enumerate() {
            for (&value, &node) in &context.values {
                let objects = &self.graph.values[node].objects;
                budget.take(1 + objects.len())?;
                if !mine.iter().any(|object| objects.contains(*object)) {
                    continue;
                }
                if context.function != function || !contexts.contains(&at) {
                    return Ok(Some(format!("{} names it in %{}", context.key, value.0)));
                }
                named.insert(value);
            }
        }
        for &value in &named {
            for &user in places.uses.get(&value).into_iter().flatten() {
                let fine = match &func.value(user).kind {
                    OpKind::ArrayGet { array, .. } | OpKind::Length(array) => *array == value,
                    OpKind::Call {
                        callee: Callee::External(name),
                        args,
                        ..
                    } => {
                        (appends(name)
                            && value == allocation
                            && args.first() == Some(&value)
                            && !args[1..].contains(&value)
                            && members.contains_key(&(function, user, Storage::CallStorage)))
                            || runtime::reads_only(name)
                    }
                    _ => false,
                };
                if !fine {
                    return Ok(Some(format!(
                        "%{} may shrink, overwrite or grow it outside the region",
                        user.0
                    )));
                }
            }
        }
        Ok(None)
    }

    /// A fixed-layout object can contribute one body's worth of dead storage.
    /// A repeated object needs a guaranteed store of each fresh instance, and
    /// a backing needs the same live array throughout its doubling growth.
    #[expect(
        clippy::too_many_arguments,
        clippy::too_many_lines,
        reason = "the obligations on a repeated member over the existing store and outcome tables"
    )]
    fn retention(
        &self,
        budget: &mut Budget,
        index: &Index<'_>,
        func: &Func,
        places: &Places,
        key: Key,
        rows: &[usize],
        mine: &[Object],
        header: BlockId,
        object_key: &dyn Fn(Object) -> Option<Key>,
    ) -> Result<Result<Retention, String>, String> {
        let Some(&(block, position)) = places.at.get(&key.1) else {
            return Ok(Err("the allocation is in no block".to_owned()));
        };
        let repeated = loops::revisits_without(func, block, Some(header));
        if key.2 == Storage::CallStorage {
            if let OpKind::Call { args, .. } = &func.value(key.1).kind
                && let Some(&array) = args.first()
            {
                return Ok(Ok(Retention::Backing {
                    array: (key.0, array, Storage::Array),
                    repeated,
                }));
            }
            return Ok(Err("the backing has no array operand".to_owned()));
        }
        if !repeated {
            return Ok(Ok(Retention::Once));
        }
        if key.2 == Storage::Array {
            return Ok(Err(
                "the batch array can be made twice per iteration".to_owned()
            ));
        }
        let contexts: BTreeSet<usize> = rows
            .iter()
            .map(|&row| self.allocations[row].context)
            .collect();
        let stores: BTreeSet<usize> = mine
            .iter()
            .flat_map(|object| index.stored.get(object).into_iter().flatten().copied())
            .collect();
        budget.take(1 + stores.len())?;
        let mut stored_in = BTreeSet::new();
        let mut holders = BTreeSet::new();
        let mut witness = BTreeSet::new();
        for store in stores {
            let store = &self.graph.stores[store];
            let (origin, [receiver, value]) =
                match self.direct_store(budget, index, store, &contexts)? {
                    Ok(site) => site,
                    Err(why) => return Ok(Err(why)),
                };
            if value != key.1 {
                return Ok(Err(format!(
                    "%{} may store an older instance",
                    origin.value.0
                )));
            }
            let limit = places
                .at
                .get(&origin.value)
                .filter(|&&(here, at)| here == block && at > position)
                .map(|&(_, at)| at);
            let ops = &func.blocks[block.0 as usize].ops;
            let between = &ops[position + 1..limit.map_or(ops.len(), |at| at + 1)];
            if let Some(why) = next_fence(budget, index, key.0, between)? {
                return Ok(Err(why));
            }
            let Some(limit) = limit else {
                return Ok(Err(format!(
                    "store %{} is outside the allocation's straight-line block",
                    origin.value.0
                )));
            };
            let bases = &self.graph.values[store.base].objects;
            budget.take(1 + bases.len())?;
            if bases.is_empty() {
                return Ok(Err("the retaining store has no known holder".to_owned()));
            }
            for &base in bases {
                let Some(holder) = object_key(base) else {
                    return Ok(Err(format!(
                        "{} holds it, outside the cohort",
                        self.graph.label(base)
                    )));
                };
                if receiver != holder.1 || holder == key {
                    return Ok(Err(format!("%{} does not name a fresh holder", receiver.0)));
                }
                match &store.slot {
                    Slot::Elements if holder.2 == Storage::Array => {
                        witness.insert(format!(
                            "appended by %{} into %{}",
                            origin.value.0, receiver.0
                        ));
                    }
                    Slot::Field(name) if holder.2 == Storage::Object => {
                        if !places
                            .at
                            .get(&receiver)
                            .is_some_and(|&(here, at)| here == block && at < limit)
                        {
                            return Ok(Err(format!(
                                "field {name} has no fresh holder in the store's block"
                            )));
                        }
                        let writers = self.field_writers(budget, base, name)?;
                        if writers > 1 {
                            return Ok(Err(format!(
                                "{writers} operations write {name} of {}: an overwritten instance would stay in the region",
                                self.graph.label(base)
                            )));
                        }
                        witness.insert(format!(
                            "written to {name} of %{} by %{}",
                            receiver.0, origin.value.0
                        ));
                    }
                    slot => return Ok(Err(format!("held in {slot:?}, which may drop it early"))),
                }
                holders.insert(holder);
            }
            stored_in.insert(origin.context);
        }
        if stored_in != contexts {
            return Ok(Err(
                "a repeated instance has no guaranteed store in every context".to_owned(),
            ));
        }
        Ok(Ok(Retention::Held {
            holders,
            witness: witness.into_iter().collect::<Vec<_>>().join("; "),
        }))
    }

    /// Lift a store and its exact operands through direct calls in entry
    /// blocks. A later callee block can be skipped. An outcome before the
    /// store can skip it even within an entry block. Formal-to-actual mapping
    /// proves which instance is stored and which concrete allocation holds it;
    /// the solved may-alias set alone cannot distinguish an older instance.
    fn direct_store(
        &self,
        budget: &mut Budget,
        index: &Index<'_>,
        store: &Store,
        contexts: &BTreeSet<usize>,
    ) -> Result<Result<(Origin, [ValueId; 2]), String>, String> {
        let mut at = store.origin;
        let body = &self.program.funcs[self.contexts[at.context].function];
        let mut values = match &body.value(at.value).kind {
            OpKind::FieldSet { object, value, .. } => [*object, *value],
            OpKind::Call {
                callee: Callee::External(name),
                args,
                ..
            } if appends(name) => {
                let &[receiver, value] = args.as_slice() else {
                    return Ok(Err("an append needs a receiver and an element".to_owned()));
                };
                [receiver, value]
            }
            OpKind::Call {
                callee: Callee::Direct(name),
                args,
                ..
            } => {
                let Some(values) = self.summary_store_operands(store, name, args) else {
                    return Ok(Err(
                        "the retaining call did not prove a direct store of its actuals".to_owned(),
                    ));
                };
                values
            }
            _ => {
                return Ok(Err(format!(
                    "%{} may overwrite the slot holding it",
                    at.value.0
                )));
            }
        };
        while !contexts.contains(&at.context) {
            budget.take(1)?;
            let context = &self.contexts[at.context];
            let function = context.function;
            let body = &self.program.funcs[function];
            let entry = BlockId(0);
            if context.fallback
                || context.repeats.own
                || self.value_blocks[function].get(&at.value) != Some(&entry)
                || !self.cycles[function]
                    .as_ref()
                    .is_ok_and(|cycles| cycles.is_cyclic(entry) == Some(false))
            {
                return Ok(Err(format!(
                    "the retaining store may be skipped or repeated in {}",
                    body.name
                )));
            }
            let ops = &body.blocks[0].ops;
            budget.take(ops.len())?;
            let Some(prefix) = ops.iter().position(|op| *op == at.value) else {
                return Ok(Err(
                    "the retaining store is not placed in the callee entry".to_owned()
                ));
            };
            if let Some(why) = next_fence(budget, index, function, &ops[..=prefix])? {
                return Ok(Err(why));
            }
            let (Some(parent), Some(call)) = (context.parent, context.call) else {
                return Ok(Err("the retaining store has no direct caller".to_owned()));
            };
            let caller = &self.program.funcs[self.contexts[parent].function];
            let OpKind::Call {
                callee: Callee::Direct(name),
                args,
                ..
            } = &caller.value(call).kind
            else {
                return Ok(Err("the retaining store has no direct caller".to_owned()));
            };
            if *name != body.name {
                return Ok(Err("the retaining store has no fixed callee".to_owned()));
            }
            for value in &mut values {
                let OpKind::Param(argument) = body.value(*value).kind else {
                    return Ok(Err(
                        "the retaining store does not name its caller's instances".to_owned(),
                    ));
                };
                let Some(&arg) = args.get(argument as usize) else {
                    return Ok(Err(
                        "the retaining store is missing a caller argument".to_owned()
                    ));
                };
                *value = arg;
            }
            at = Origin {
                context: parent,
                value: call,
            };
        }
        Ok(Ok((at, values)))
    }

    /// Parametric leaf summaries execute one straight-line body and record
    /// their stores at the call's origin. The exact actual nodes identify both
    /// operands, including a distinct store-version node in a report solve.
    fn summary_store_operands(
        &self,
        store: &Store,
        name: &str,
        args: &[ValueId],
    ) -> Option<[ValueId; 2]> {
        let summary = self.summaries[*self.by_name.get(name)?].as_ref()?;
        if !summary
            .parameters
            .iter()
            .all(|slot| args.get(*slot as usize).is_some())
        {
            return None;
        }
        let context = &self.contexts[store.origin.context];
        let mut actuals = args
            .iter()
            .filter_map(|&arg| context.values.get(&arg).map(|&node| (arg, node)));
        let (receiver, _) = actuals.clone().find(|&(_, node)| node == store.base)?;
        let (value, _) = actuals.find(|&(_, node)| {
            node == store.version || self.graph.flow_from(node).0.contains(store.version)
        })?;
        Some([receiver, value])
    }

    /// How many stores may write field `name` of `object`, including each
    /// store in a parametric summary that shares the call's origin.
    fn field_writers(
        &self,
        budget: &mut Budget,
        object: Object,
        name: &str,
    ) -> Result<usize, String> {
        let class = self.graph.class_members(self.graph.representative(object));
        budget.take(self.graph.stores.len())?;
        Ok(self
            .graph
            .stores
            .iter()
            .filter(|store| {
                matches!(&store.slot, Slot::Field(field) if field == name)
                    && self.graph.values[store.base]
                        .objects
                        .iter()
                        .any(|base| class.contains(base))
            })
            .count())
    }
}

/// One loop's outcome: its cohort, if any, and a verdict per candidate.
#[derive(Default)]
struct LoopCohort {
    cohort: Option<Cohort>,
    verdicts: BTreeMap<Key, Result<Witness, String>>,
}

impl LoopCohort {
    fn refused(
        members: &BTreeMap<Key, &[usize]>,
        rejected: BTreeMap<Key, String>,
        why: &str,
    ) -> Self {
        Self {
            cohort: None,
            verdicts: rejected
                .into_iter()
                .map(|(key, why)| (key, Err(why)))
                .chain(members.keys().map(|&key| (key, Err(why.to_owned()))))
                .collect(),
        }
    }
}

/// A batch has one growing root. Prove chains from the root outward so a
/// cycle of retaining stores cannot stand as its own lifetime proof.
fn batch_array(
    budget: &mut Budget,
    retained: &BTreeMap<Key, Retention>,
) -> Result<Result<ValueId, &'static str>, String> {
    let mut arrays = retained
        .keys()
        .copied()
        .filter(|key| key.2 == Storage::Array);
    let Some(array) = arrays.next() else {
        return Ok(Err("the repeated members have no append-only batch array"));
    };
    if arrays.next().is_some() {
        return Ok(Err(
            "independent batch arrays may die at different frontiers",
        ));
    }
    let mut attached = BTreeSet::from([array]);
    loop {
        let before = attached.len();
        for (&key, retention) in retained {
            budget.take(1)?;
            let holds = match retention {
                Retention::Once => false,
                Retention::Backing { array, .. } => attached.contains(array),
                Retention::Held { holders, .. } => {
                    budget.take(holders.len())?;
                    holders.iter().all(|holder| attached.contains(holder))
                }
            };
            if holds {
                attached.insert(key);
            }
        }
        if attached.len() == before {
            break;
        }
    }
    if retained
        .iter()
        .any(|(key, retention)| !matches!(retention, Retention::Once) && !attached.contains(key))
    {
        return Ok(Err(
            "a repeated member does not stay attached to the batch array",
        ));
    }
    Ok(Ok(array.1))
}

/// The part of a member's lifetime after its last load from the array must
/// stay in that load's block. A chain of slot reads without an intervening
/// writer or call borrows from its container through the last reader, as it
/// does under ordinary reference counting.
fn local_read(
    budget: &mut Budget,
    places: &Places,
    func: &Func,
    value: ValueId,
) -> Result<bool, String> {
    let Some(&(block, first)) = places.at.get(&value) else {
        return Ok(false);
    };
    if places.terminator_reads.contains(&value) {
        return Ok(false);
    }
    let mut last = first;
    for user in places.uses.get(&value).into_iter().flatten() {
        budget.take(1)?;
        let Some(&(here, at)) = places.at.get(user) else {
            return Ok(false);
        };
        let reads_through = match func.value(*user).kind {
            OpKind::FieldGet { object, .. } => value == object,
            OpKind::ArrayGet { array, index, .. } => value == array && value != index,
            OpKind::Length(container) => container == value,
            _ => false,
        };
        if here != block || !reads_through {
            return Ok(false);
        }
        last = last.max(at);
    }
    budget.take(last - first)?;
    Ok(func.blocks[block.0 as usize].ops[first..=last]
        .iter()
        .all(|op| {
            !matches!(
                func.value(*op).kind,
                OpKind::Call { .. }
                    | OpKind::GlobalSet { .. }
                    | OpKind::FieldSet { .. }
                    | OpKind::OpenFieldSet { .. }
                    | OpKind::ArraySet { .. }
                    | OpKind::Release(_)
            )
        }))
}

fn next_fence(
    budget: &mut Budget,
    index: &Index<'_>,
    function: usize,
    ops: &[ValueId],
) -> Result<Option<String>, String> {
    budget.take(ops.len())?;
    Ok(ops.iter().find_map(|op| {
        index.fences[function]
            .get(op)
            .map(|fence| format!("%{} can skip the retaining store: {}", op.0, fence.reason))
    }))
}

/// The block each iteration enters once: the header's only successor in the
/// loop, entered from nothing else. It dominates every block of the loop but
/// the header, so a handle made first in it is defined wherever a member is.
fn opening(func: &Func, natural: &loops::NaturalLoop) -> Option<BlockId> {
    let mut inside: Vec<BlockId> = func.blocks[natural.header.0 as usize]
        .terminator
        .successors()
        .into_iter()
        .filter(|successor| natural.members.contains(successor))
        .collect();
    inside.dedup();
    let [open] = inside[..] else {
        return None;
    };
    if open == natural.header {
        return None;
    }
    let entered_only_from_header = func.blocks.iter().enumerate().all(|(index, block)| {
        index == natural.header.0 as usize || !block.terminator.successors().contains(&open)
    });
    entered_only_from_header.then_some(open)
}
