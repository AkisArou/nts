//! One pre-counting memory graph. Native frame placement reads its allocation
//! proof, and diagnostic and instrumented emission read the same decisions.
//! The graph also supplies typed facts about the array layouts each storage
//! position can hold.
//! The shared escaping-outcome primitive also seals entry conventions; that
//! primitive computes neither memory homes nor per-value ownership.
//!
//! SSA copies are directional inclusions. Heap slots are keyed by allocation
//! identity and semantic field storage, joining all possible writes across
//! layouts that name the same slot.
//! In particular, a singleton *site* is never treated as a singleton instance.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use super::{
    Callee, Func, HirType, ManagedType, Memory, OpKind, Program, ValueId, accumulators,
    contents::{CollectionSlot, Unknown, ValueFact},
    tables::{self, SlotRole},
};

/// Which storage a field names: two fields with one storage are one slot of
/// whatever object holds them. A public name is the same slot in every layout
/// that has it (a subclass, a structural view, an anonymous type); a `#` name
/// is per declaring class. The memory graph keys its heap slots by this, and
/// [`super::bounds`] asks it whether a field write can replace an array a
/// read of another layout's field returned.
pub(crate) fn field_storage(field: &super::Field) -> (&super::PropertyKey, Option<super::TypeId>) {
    let owner = if matches!(field.name, super::PropertyKey::Private(_)) {
        field.declared_by
    } else {
        None
    };
    (&field.name, owner)
}

mod build;
mod census;
mod cohort;
mod comparison;
mod events;
mod graph;
mod id_set;
mod lifetime;
pub(super) mod outcomes;
mod placement;
mod report;
mod retention;
mod roots;
pub(super) mod storage;
mod summary;

pub use super::regions::placement::Storage;
pub(super) use build::Placement;
pub(super) use build::inspection::hidden_field_readers;
pub use census::{Census, EmissionSites, SiteSlots};
pub(super) use cohort::Plan as CohortPlan;
pub use cohort::Witness as CohortWitness;
pub use comparison::{
    Comparison, ContextArrival, ContextId, ContextView, Variant as LegacyVariant,
};
pub use events::LaterWrite;
pub use placement::Decision;
pub use report::{
    CaptureWrite, Edge, Frontier, FunctionSummary, Hold, Holder, LegacyAgreement, Outcome, Proof,
    Reached, Report, RetainedBytes, Retention, Root, Site, SlotFact, StoreVersion, Value,
};
pub(super) use roots::CycleSeal;
pub use roots::RootWork;

type ValueSite = (usize, ValueId);

/// The immutable HIR revision a preparation asked the memory solver about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SolveRevision {
    BeforeFramePlacement,
    BeforeCounting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Solve {
    pub revision: SolveRevision,
    pub work: usize,
}

/// One writer in prepared HIR. A copy is a writer whose payload comes from
/// the source collection's slot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContentsWriter {
    pub function: usize,
    pub operation: ValueId,
    pub fact: ValueFact,
}

#[derive(Debug, Clone, Copy)]
struct WriterEvidence {
    writer: ContentsWriter,
    // Known payloads commute. An unresolved writer keeps the reason from its
    // first unresolved store, in the graph's store order.
    unresolved_at: Option<usize>,
}

impl WriterEvidence {
    fn identity(self) -> ValueSite {
        (self.writer.function, self.writer.operation)
    }

    fn join(self, next: Self) -> Self {
        let earlier = match (self.unresolved_at, next.unresolved_at) {
            (Some(left), Some(right)) => left <= right,
            (None, Some(_)) => false,
            _ => true,
        };
        let (first, last) = if earlier { (self, next) } else { (next, self) };
        Self {
            writer: ContentsWriter {
                fact: first.writer.fact.join(last.writer.fact),
                ..first.writer
            },
            unresolved_at: first.unresolved_at,
        }
    }
}

type WriterGroup = Arc<[WriterEvidence]>;

#[derive(Debug, Default, Clone)]
enum WriterGroups {
    #[default]
    Empty,
    One(WriterGroup),
    Several(Vec<WriterGroup>),
}

impl WriterGroups {
    fn push(&mut self, group: &WriterGroup) {
        match self {
            Self::Empty => *self = Self::One(Arc::clone(group)),
            Self::One(first) => *self = Self::Several(vec![Arc::clone(first), Arc::clone(group)]),
            Self::Several(groups) => groups.push(Arc::clone(group)),
        }
    }

    fn writers(&self) -> Vec<ContentsWriter> {
        let groups = match self {
            Self::Empty => return Vec::new(),
            Self::One(group) => return group.iter().map(|record| record.writer).collect(),
            Self::Several(groups) => groups,
        };
        let mut merged = BTreeMap::<_, WriterEvidence>::new();
        for &record in groups.iter().flat_map(|group| group.iter()) {
            merged
                .entry(record.identity())
                .and_modify(|previous| *previous = previous.join(record))
                .or_insert(record);
        }
        merged.into_values().map(|record| record.writer).collect()
    }
}

/// The two independently proved slots of an allocation and their witnesses.
#[derive(Debug, Clone)]
pub struct ContentsAllocation {
    pub function: usize,
    pub value: ValueId,
    pub key: ValueFact,
    pub value_slot: ValueFact,
    key_writers: WriterGroups,
    value_writers: WriterGroups,
    pub open_route: Option<String>,
}

impl ContentsAllocation {
    /// Expand source-ordered writer witnesses only for the requested slot.
    #[must_use]
    pub fn writers(&self, slot: CollectionSlot) -> Vec<ContentsWriter> {
        match slot {
            CollectionSlot::Key => self.key_writers.writers(),
            CollectionSlot::Value => self.value_writers.writers(),
        }
    }
}

#[derive(Default, Debug)]
struct ContentsProjection {
    slots: BTreeMap<(usize, ValueId, CollectionSlot), ValueFact>,
    raw: BTreeSet<ValueSite>,
    allocations: Vec<ContentsAllocation>,
    work: usize,
    failed: Option<Unknown>,
}

/// Collection payload proofs indexed by the function and value of one
/// immutable, prepared HIR revision.
#[derive(Debug)]
pub struct Contents<'p> {
    program: &'p Program,
    projection: ContentsProjection,
    demand: Vec<bool>,
    observation: bool,
}

#[derive(Clone, Copy)]
enum ContentsConsumer {
    /// A `Map` or `Set`: native layout selection and counting consume its
    /// writer set.
    ColumnAllocation,
    CleanupAllocation,
    Read {
        receiver: ValueId,
        slot: CollectionSlot,
        optional: bool,
        global_record: bool,
    },
}

impl ContentsConsumer {
    fn of(function: &Func, id: ValueId) -> Option<Self> {
        let op = function.values.get(id.0 as usize)?;
        let OpKind::Call {
            callee: Callee::External(helper),
            args,
            ..
        } = &op.kind
        else {
            return None;
        };
        match tables::slot_role(helper)? {
            SlotRole::Allocate
                if matches!(
                    helper.as_str(),
                    "nts_table_new" | "nts_table_new_null_proto"
                ) =>
            {
                None
            }
            SlotRole::Allocate => Some(Self::ColumnAllocation),
            SlotRole::Copy => Some(Self::CleanupAllocation),
            SlotRole::Read { slot, optional } => {
                let receiver = *args.first()?;
                let base = function.value(receiver);
                Some(Self::Read {
                    receiver,
                    slot,
                    optional,
                    global_record: matches!(base.ty, HirType::Managed(ManagedType::Table(..)))
                        && matches!(base.kind, OpKind::GlobalGet(_)),
                })
            }
            _ => None,
        }
    }
}

impl<'p> Contents<'p> {
    pub(super) fn for_preparation(
        program: &'p Program,
        provider: Memory,
        native_layouts: bool,
        numbers: &accumulators::Discovery,
        observation: bool,
        foreign_counts: bool,
    ) -> Option<Self> {
        let counting = provider == Memory::ReferenceCounting;
        let mut demand = Vec::with_capacity(program.funcs.len());
        let mut readers = Vec::new();
        for (index, function) in program.funcs.iter().enumerate() {
            let mut required = false;
            let mut local_read = false;
            let mut any_read = false;
            for &id in function.blocks.iter().flat_map(|block| &block.ops) {
                // Native layout selection reads the proof at every access a
                // raw column can rewrite, wherever its receiver came from.
                required |= native_layouts && tables::needs_native_column_proof(function, id);
                // A cursor read claimed at its view's type is licensed only by
                // this proof, on every backend (`hir::claims`).
                required |= super::claims::is_claim(&function.value(id).kind);
                // So is the constant `typeof` of a claimed read folds to.
                required |= matches!(
                    function.value(id).kind,
                    OpKind::TagOf { value } if super::claims::reads_a_cursor(function, value)
                );
                match ContentsConsumer::of(function, id) {
                    Some(ContentsConsumer::ColumnAllocation) => {
                        required |= counting || native_layouts;
                    }
                    Some(ContentsConsumer::CleanupAllocation) => required |= counting,
                    Some(ContentsConsumer::Read { global_record, .. }) => {
                        local_read |= !global_record;
                        any_read = true;
                    }
                    None => {}
                }
            }
            if counting && any_read {
                readers.push(index);
            }
            if local_read {
                required |= counting
                    || numbers.reads_contents(index, function, |id| {
                        matches!(
                            ContentsConsumer::of(function, id),
                            Some(ContentsConsumer::Read {
                                global_record: false,
                                ..
                            })
                        )
                    });
            }
            demand.push(required);
        }
        // A direct global Record read can use the shared proof when another
        // consumer already needs it. Such a read had no closed local proof.
        if demand.iter().any(|&required| required) {
            for function in readers {
                demand[function] = true;
            }
        } else if !observation {
            return None;
        }
        Some(Self::solve(
            program,
            Limits::default(),
            demand,
            observation,
            foreign_counts,
        ))
    }

    /// Ask explicitly for the whole revision's contents, including allocations
    /// with no production optimization consumer.
    #[must_use]
    pub fn observe(program: &'p Program) -> Self {
        Self::observe_with_limits(program, Limits::default())
    }

    #[must_use]
    pub fn observe_with_limits(program: &'p Program, limits: Limits) -> Self {
        Self::solve(
            program,
            limits,
            Vec::new(),
            true,
            super::own::holds_foreign_counts(program),
        )
    }

    fn solve(
        program: &'p Program,
        limits: Limits,
        demand: Vec<bool>,
        observation: bool,
        foreign_counts: bool,
    ) -> Self {
        debug_assert!(
            observation || demand.iter().any(|&required| required),
            "collection contents solve requires a consumer"
        );
        Self {
            program,
            projection: build::contents(program, limits, foreign_counts),
            demand,
            observation,
        }
    }

    pub(super) fn demanded(&self, function: usize) -> bool {
        self.demand.get(function).copied().unwrap_or(false)
    }

    pub(super) fn has_consumers(&self) -> bool {
        self.demand.iter().any(|&required| required)
    }

    #[must_use]
    pub fn slot(&self, function: usize, receiver: ValueId, slot: CollectionSlot) -> ValueFact {
        debug_assert!(
            self.observation || self.demanded(function),
            "collection contents queried without demand in function {function}"
        );
        self.projection
            .slots
            .get(&(function, receiver, slot))
            .copied()
            .unwrap_or(ValueFact::Unknown(
                self.failure().unwrap_or(Unknown::NotAnalysed),
            ))
    }

    pub(super) fn read(&self, function: usize, id: ValueId) -> Option<ValueFact> {
        let ContentsConsumer::Read {
            receiver,
            slot,
            optional,
            ..
        } = ContentsConsumer::of(self.program.funcs.get(function)?, id)?
        else {
            return None;
        };
        let fact = self.slot(function, receiver, slot);
        Some(if optional {
            fact.join(ValueFact::undefined())
        } else {
            fact
        })
    }

    #[must_use]
    pub fn allocations(&self) -> &[ContentsAllocation] {
        &self.projection.allocations
    }

    #[must_use]
    pub const fn work(&self) -> usize {
        self.projection.work
    }

    #[must_use]
    pub const fn failure(&self) -> Option<Unknown> {
        self.projection.failed
    }

    /// Whether every allocation `value` can name has a closed writer set,
    /// is used through compatible views and holds only numbers in `column`.
    pub(super) fn raw_number_column(
        &self,
        function: usize,
        value: ValueId,
        column: CollectionSlot,
    ) -> bool {
        self.projection.raw.contains(&(function, value))
            && self.slot(function, value, column).numeric().is_some()
    }

    #[must_use]
    pub const fn program(&self) -> &'p Program {
        self.program
    }
}

/// The layouts of the arrays a storage position can hold. Joining both
/// alternatives says nothing about whether either allocation can change size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ArrayGrowth {
    #[default]
    Fixed,
    Growable,
    Mixed,
}

impl ArrayGrowth {
    #[must_use]
    pub fn join(self, other: Self) -> Self {
        if self == other { self } else { Self::Mixed }
    }
}

/// Array representations by final HIR function/value and storage position.
/// A failed producer has no fixed-array witness.
#[derive(Debug, Default)]
pub struct ArrayGrowthFacts {
    values: Vec<Vec<Option<ArrayGrowth>>>,
    returns: Vec<Option<ArrayGrowth>>,
    globals: Vec<Option<ArrayGrowth>>,
    fields: std::collections::BTreeMap<(usize, usize), ArrayGrowth>,
    failed: bool,
}

impl ArrayGrowthFacts {
    #[must_use]
    pub fn of(program: &Program) -> Self {
        if program
            .funcs
            .iter()
            .flat_map(|func| &func.values)
            .any(|op| is_array(&op.ty))
        {
            build::array_growth(program, Limits::default())
        } else {
            Self::default()
        }
    }

    fn observed(&self, growth: Option<ArrayGrowth>) -> ArrayGrowth {
        growth.unwrap_or(if self.failed {
            ArrayGrowth::Growable
        } else {
            ArrayGrowth::Fixed
        })
    }

    #[must_use]
    pub fn value(&self, function: usize, value: ValueId) -> ArrayGrowth {
        self.observed(
            self.values
                .get(function)
                .and_then(|row| row.get(value.0 as usize))
                .copied()
                .flatten(),
        )
    }

    #[must_use]
    pub fn returned(&self, function: usize) -> ArrayGrowth {
        self.observed(self.returns.get(function).copied().flatten())
    }

    #[must_use]
    pub fn global(&self, global: usize) -> ArrayGrowth {
        self.observed(self.globals.get(global).copied().flatten())
    }

    #[must_use]
    pub fn field(&self, layout: usize, field: usize) -> Option<ArrayGrowth> {
        self.fields
            .get(&(layout, field))
            .copied()
            .or(self.failed.then_some(ArrayGrowth::Growable))
    }
}

fn is_array(ty: &super::HirType) -> bool {
    match ty {
        super::HirType::Managed(super::ManagedType::Array(_)) => true,
        super::HirType::PossiblyUndefined(payload) => is_array(payload),
        _ => false,
    }
}

#[cfg(test)]
std::thread_local! {
    static ANALYSIS_RUNS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn analysis_runs() -> usize {
    ANALYSIS_RUNS.with(std::cell::Cell::get)
}

/// Internal resource limits, independent of allocator choices. Every exhausted
/// limit invalidates the unfinished answer, including its dependents, except
/// the context limit, which merges contexts and names `ContextBudget`.
///
/// Every limit scales with the program (decision P-7). A function has at most
/// `contexts_per_function` caller-specific contexts and one merged context
/// for every later caller, so the operations analysed in all contexts are at
/// most `(contexts_per_function + 1) x` the program's: the same input that
/// sizes the work and edge budgets. Context depth needs no bound of its own:
/// a recursive call reuses its ancestor's context, so a chain is at most the
/// height of the condensed call graph, and the per-function limit bounds how
/// many chains there are.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub work_per_operation: usize,
    pub edges_per_operation: usize,
    pub contexts_per_function: usize,
    pub aliases_per_value: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            work_per_operation: 256,
            edges_per_operation: 8,
            contexts_per_function: 4,
            aliases_per_value: 8,
        }
    }
}

/// Stable source identity. A call's returned alias is not another allocation.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SiteId {
    pub function: String,
    pub value: u32,
    pub storage: Storage,
}

/// A home requires an independent proof. The cohort variant is reserved for
/// a sealed lifetime, retention and runtime-edge contract, not a candidate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Home {
    Immortal,
    Frame,
    Cohort { owner: String },
    Heap(Reason),
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Reason {
    WorkBudget,
    EdgeBudget,
    ContextBudget,
    Outside(String),
    Returned(String),
    OutlivesFrame(String),
    RepeatedInstances,
    StorageBoundUnproved,
    FrameReleaseUnproved(String),
    RuntimeRootContract,
    ManualStorage,
    ProducerUnproved,
    WeakUnionBudget,
    StoreOrderBudget,
    UnsealedWriter(String),
    BindingIdentityUnproved(String),
    RetainedEnvironment(String),
    MissingOutcome(String),
    InvalidControlFlow(String),
    UnsupportedPhase(String),
}

pub(super) fn frame_placement(
    program: &Program,
    provider: Memory,
    foreign_counts: bool,
    cycles: Option<&super::Cycles>,
    observe: bool,
) -> Placement {
    trace_analysis(program);
    build::placement(
        program,
        provider,
        Limits::default(),
        foreign_counts,
        cycles,
        observe,
    )
}

fn trace_analysis(program: &Program) {
    #[cfg(test)]
    ANALYSIS_RUNS.with(|runs| runs.set(runs.get() + 1));
    if std::env::var_os("NTS_MEMORY_SOLVER_TRACE").is_some() {
        eprintln!("memory-solver-run\tfunctions={}", program.funcs.len());
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Multiplicity {
    One { witness: String },
    Bounded { limit: usize, witness: String },
    Unbounded { witness: String },
}

/// Facts are borrowed from exactly this immutable program revision. Mutation
/// cannot overlap a query. The detached report contains diagnostics, not an
/// allocation permission that a later revision could accidentally consume.
#[derive(Debug)]
pub struct Analysis<'p> {
    program: &'p Program,
    report: Report,
}

impl<'p> Analysis<'p> {
    /// The analysis for one build mode: `provider` decides whether the
    /// cycle collector exists, and so which collector roots there are.
    #[must_use]
    pub fn of(program: &'p Program, provider: Memory) -> Self {
        Self::with_limits(program, provider, Limits::default())
    }

    #[must_use]
    pub fn with_limits(program: &'p Program, provider: Memory, limits: Limits) -> Self {
        Self::with_foreign_counts(
            program,
            provider,
            limits,
            super::own::holds_foreign_counts(program),
        )
    }

    pub(super) fn with_foreign_counts(
        program: &'p Program,
        provider: Memory,
        limits: Limits,
        foreign_counts: bool,
    ) -> Self {
        trace_analysis(program);
        Self {
            program,
            report: build::analyze(program, provider, limits, foreign_counts),
        }
    }

    #[must_use]
    pub const fn report(&self) -> &Report {
        &self.report
    }

    #[must_use]
    pub const fn program(&self) -> &'p Program {
        self.program
    }

    #[must_use]
    pub fn into_report(self) -> Report {
        self.report
    }
}

/// The legacy answer is observed along actual post-rewrite call edges. Clone
/// identity comes from the writer that made the clone, never its printed name.
impl Report {
    pub(super) fn emission_sites(
        &self,
        program: &Program,
        clones: &rustc_hash::FxHashMap<String, String>,
        entries: &[super::own::EntryDecision],
        slots: &[super::contents::slots::versioning::Lineage],
    ) -> Result<EmissionSites, String> {
        comparison::emission_sites(self, program, clones, entries, slots)
    }

    pub(super) fn compare_legacy(
        &mut self,
        program: &Program,
        provider: Memory,
        clones: &rustc_hash::FxHashMap<String, String>,
        entries: &[super::own::EntryDecision],
        slots: &[super::contents::slots::versioning::Lineage],
    ) {
        comparison::compare(self, program, provider, clones, entries, slots);
    }
}

#[cfg(test)]
mod tests {
    use super::analysis_runs;
    use crate::hir::{self, Memory, Options, PreparationOptions, RawProgram};
    use nts_semantic_schema::SemanticSnapshot;

    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "collection contents solve requires a consumer")]
    fn a_contents_solve_requires_program_demand() {
        super::Contents::solve(
            &hir::Program::default(),
            super::Limits::default(),
            Vec::new(),
            false,
            false,
        );
    }

    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "collection contents queried without demand in function 1")]
    fn a_contents_query_requires_demand_in_its_function() {
        let contents = super::Contents {
            program: &hir::Program::default(),
            projection: super::ContentsProjection::default(),
            demand: vec![true, false],
            observation: false,
        };
        let _ = contents.slot(1, hir::ValueId(0), super::CollectionSlot::Value);
    }

    #[test]
    #[allow(clippy::expect_used)]
    fn native_preparation_and_observation_each_solve_frame_placement_once() {
        let snapshot = SemanticSnapshot::default();
        for (backend, provider) in [
            crate::hir::backend::Backend::C,
            crate::hir::backend::Backend::Llvm,
        ]
        .into_iter()
        .flat_map(|backend| {
            [Memory::NoGc, Memory::ReferenceCounting, Memory::HostGc]
                .map(|provider| (backend, provider))
        }) {
            let options = Options {
                provider,
                ..Options::new(backend, crate::hir::EntryUnwind::Terminal)
            };
            let before = analysis_runs();
            let expected_runs = usize::from(provider != Memory::HostGc);
            let normal = hir::prepare_with(&snapshot, &options).expect("the control prepares");
            assert!(normal.memory.is_none());
            assert_eq!(
                analysis_runs() - before,
                expected_runs,
                "ordinary preparation must solve native frame placement once"
            );

            let observed = RawProgram::lower(&snapshot, options.entry_files, options.foreign)
                .into_unverified_with_memory(&PreparationOptions::from(&options));
            assert_eq!(analysis_runs() - before, 2 * expected_runs);
            assert_eq!(observed.memory.is_some(), provider != Memory::HostGc);
            assert_eq!(
                format!("{:?}", normal.program),
                format!("{:?}", observed.program)
            );
            println!(
                "memory-demand-control\tbackend={backend:?}\tprovider={provider:?}\tnormal={expected_runs}\tdiagnostic={expected_runs}"
            );
        }
    }
}
