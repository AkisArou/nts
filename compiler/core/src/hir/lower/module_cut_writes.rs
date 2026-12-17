//! Module writes that may be lost when a source statement is cut.

use nts_diagnostics::Location;
use nts_semantic_schema::{Library, PropertyKey, SymbolId, VariableKind};
use rustc_hash::{FxHashMap, FxHashSet};

pub(super) mod host_reach;
mod promises;
mod reachable;
mod region;
mod source_facts;
use reachable::{Literal, Reachable};
pub(super) use source_facts::{ReferenceUse, replay_type_only};

use super::capture_discovery::ClosureSource;
use super::closure_bodies::{
    closure_aliases, closure_body_name, closure_copy, receiving_function_name,
};
use super::{
    Callee, Copy, Diagnostic, Func, FuncBuilder, HirType, Lowered, ManagedType, NodeId, OpKind,
    Shared, TypeId, closure_index, closure_names, initialization, is_static_member_symbol, syntax,
};
use crate::hir::{Op, ValueId, is_closure_type, runtime};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CutProbe {
    Ordinary,
    Collect,
    Opaque(NodeId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct RegisteredCallback {
    index: usize,
    registry: Option<NodeId>,
}

pub(super) enum CutEffect {
    Write(u32),
    Register(RegisteredCallback),
    Region(NodeId),
    Host(host_reach::Call),
}

pub(super) struct FinalizerInput {
    symbol: SymbolId,
    registered: Vec<NodeId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AuthoredBody {
    Function(NodeId),
    Member {
        owner: NodeId,
        member: NodeId,
        instance: Option<TypeId>,
    },
}

impl AuthoredBody {
    fn declaration(self) -> NodeId {
        match self {
            Self::Function(declaration) => declaration,
            Self::Member { member, .. } => member,
        }
    }

    fn lower(self, probe: &mut FuncBuilder) -> Result<Func, Diagnostic> {
        match self {
            Self::Function(declaration) => probe.lower_function(declaration),
            Self::Member {
                owner,
                member,
                instance,
            } => probe.lower_method_of(owner, member, instance),
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct RefusedBody {
    body: AuthoredBody,
    copy: Copy,
    retyped_symbols: std::collections::BTreeMap<u32, HirType>,
    member_retyped: FxHashSet<u32>,
}

impl Lowered {
    /// Record the source selected by the emitted call, with the copy context
    /// used to lower it. A name shared by two bodies cannot select either.
    fn record_refused_body(
        &mut self,
        name: String,
        body: AuthoredBody,
        copy: &Copy,
        builder: &FuncBuilder,
    ) {
        match self.refused_bodies.entry(name) {
            std::collections::hash_map::Entry::Vacant(slot) => {
                slot.insert(Some(RefusedBody {
                    body,
                    copy: copy.clone(),
                    retyped_symbols: builder.retyped_symbols.clone(),
                    member_retyped: builder.member_retyped.clone(),
                }));
            }
            std::collections::hash_map::Entry::Occupied(mut slot) => {
                if slot
                    .get()
                    .as_ref()
                    .is_some_and(|earlier| earlier.body != body)
                {
                    slot.insert(None);
                }
            }
        }
    }

    pub(super) fn record_refused_function(
        &mut self,
        name: &str,
        declaration: NodeId,
        copy: &Copy,
        builder: &FuncBuilder,
    ) {
        let body = AuthoredBody::Function(declaration);
        self.record_refused_body(name.to_owned(), body, copy, builder);
        if builder.declaration_reads_this(declaration) {
            self.record_refused_body(receiving_function_name(name), body, copy, builder);
        }
    }

    pub(super) fn record_refused_member(
        &mut self,
        name: String,
        (owner, member, instance): (NodeId, NodeId, Option<TypeId>),
        copy: &Copy,
        builder: &FuncBuilder,
    ) {
        self.record_refused_body(
            name,
            AuthoredBody::Member {
                owner,
                member,
                instance,
            },
            copy,
            builder,
        );
    }
}

/// A partial lowering never certifies a write set. Any edge whose effects we
/// cannot prove must keep the program's conservative set of possible writes.
pub(super) struct CutWrites {
    written: Option<FxHashSet<u32>>,
    labels: Vec<nts_diagnostics::Label>,
}

#[derive(Clone, Copy, Debug)]
struct HostWrite {
    call: Location,
    callable: Location,
    write: Location,
}

#[derive(Clone, Debug)]
struct Fallback {
    site: Location,
    rule: String,
}

impl Fallback {
    fn new(site: Location, rule: impl Into<String>) -> Self {
        Self {
            site,
            rule: rule.into(),
        }
    }
}

type EffectResult = Result<(), Fallback>;

impl CutWrites {
    pub(super) fn include(
        self,
        shared: &Shared,
        probe: &FuncBuilder,
        into: &mut Vec<u32>,
    ) -> Vec<nts_diagnostics::Label> {
        match self.written {
            Some(written) => into.extend(written),
            None => into.extend(probe.module.possible_cut_writes.get_or_init(|| {
                // This census belongs to the whole program. In particular it
                // cannot depend on the locals of the first cut that asks.
                shared
                    .builder(probe.snapshot, probe.foreign, Copy::default())
                    .all_cut_writes()
            })),
        }
        self.labels
    }
}

struct Effects<'a> {
    shared: &'a Shared,
    lowered: &'a Lowered,
    calls: FxHashMap<String, Vec<Option<Literal>>>,
    refused_bodies: FxHashSet<String>,
    closures: FxHashSet<(RegisteredCallback, bool)>,
    host_bodies: FxHashSet<host_reach::Callable>,
    escaped_host_bodies: bool,
    widened_host_bodies: bool,
    replaying_host_summary: bool,
    host_context: Option<(Location, Location)>,
    host_writes: FxHashMap<u32, HostWrite>,
    written: FxHashSet<u32>,
    labels: Vec<nts_diagnostics::Label>,
    fallback: Option<Fallback>,
    regions: FxHashSet<(NodeId, String)>,
    foreign_counts: Option<bool>,
}

impl<'a> Effects<'a> {
    fn new(shared: &'a Shared, lowered: &'a Lowered) -> Self {
        Self {
            shared,
            lowered,
            calls: FxHashMap::default(),
            refused_bodies: FxHashSet::default(),
            closures: FxHashSet::default(),
            host_bodies: FxHashSet::default(),
            escaped_host_bodies: false,
            widened_host_bodies: false,
            replaying_host_summary: false,
            host_context: None,
            host_writes: FxHashMap::default(),
            written: FxHashSet::default(),
            labels: Vec::new(),
            fallback: None,
            regions: FxHashSet::default(),
            foreign_counts: None,
        }
    }

    fn finish(mut self, result: EffectResult) -> CutWrites {
        match result {
            Ok(()) => {
                let mut writes: Vec<_> =
                    std::mem::take(&mut self.host_writes).into_iter().collect();
                writes.sort_unstable_by_key(|&(global, _)| global);
                for (global, witness) in writes {
                    if let Some(binding) = self.lowered.program.globals.get(global as usize) {
                        self.label(witness.call, "this host edge can invoke authored code");
                        self.label(
                            witness.callable,
                            "authored callable reachable from the host",
                        );
                        self.label(witness.write, format!("writes `{}`", binding.name));
                    }
                }
            }
            Err(ref fallback) => self.label(
                fallback.site,
                format!("full binding-write set: {}", fallback.rule),
            ),
        }
        CutWrites {
            written: result.ok().map(|()| self.written),
            labels: self.labels,
        }
    }

    fn write(&mut self, global: u32, at: Location) {
        self.written.insert(global);
        if let Some((call, callable)) = self.host_context {
            self.host_writes.entry(global).or_insert(HostWrite {
                call,
                callable,
                write: at,
            });
        }
    }

    fn call_from_region(&mut self, probe: &FuncBuilder, at: NodeId, callee: &Callee) -> Option<()> {
        // A placed body still uses the call graph. A refused direct body
        // reached with opaque inputs can be walked as source immediately.
        if let Callee::Direct(name) = callee
            && let Some(Some(source)) = self.lowered.refused_bodies.get(name)
            && !self
                .lowered
                .program
                .funcs
                .iter()
                .any(|function| function.name == *name)
        {
            let context = Self::refused_probe(self.shared, probe, source, CutProbe::Collect);
            let declaration = source.body.declaration();
            if self
                .regions
                .contains(&(declaration, context.suffix.clone()))
            {
                return Some(());
            }
            self.label(
                probe.location(declaration),
                format!("opaque replay reached refused authored body {name}"),
            );
            return self.visit_authored_region(&context, declaration);
        }
        let result = self.call(probe, callee, probe.location(at), None, std::iter::empty());
        self.note_region_result(result)
    }

    fn label(&mut self, location: nts_diagnostics::Location, message: impl Into<String>) {
        self.labels.push(nts_diagnostics::Label {
            location,
            message: message.into(),
        });
    }

    fn unresolved(
        &mut self,
        at: nts_diagnostics::Location,
        reason: impl std::fmt::Display,
    ) -> Option<()> {
        self.fallback
            .get_or_insert_with(|| Fallback::new(at, reason.to_string()));
        None
    }

    fn note_region_result(&mut self, result: EffectResult) -> Option<()> {
        match result {
            Ok(()) => Some(()),
            Err(why) => {
                self.fallback.get_or_insert(why);
                None
            }
        }
    }

    fn region_result(&mut self, result: Option<()>, at: Location) -> EffectResult {
        result.ok_or_else(|| {
            self.fallback
                .take()
                .unwrap_or_else(|| Fallback::new(at, "unresolved opaque region"))
        })
    }

    fn writes_only_array_storage(&mut self, probe: &FuncBuilder, name: &str) -> bool {
        // The same helper contract used by field borrows. With no counted
        // foreign handles, releasing a removed element cannot re-enter source.
        crate::hir::keeps_field_borrows(name)
            && probe.foreign.is_empty()
            && !*self
                .foreign_counts
                .get_or_insert_with(|| crate::hir::own::holds_foreign_counts(&self.lowered.program))
    }

    fn body(
        &mut self,
        probe: &FuncBuilder,
        values: &[Op],
        blocks: &[crate::hir::Block],
        arguments: &[Option<Literal>],
        placed_effects: Option<&FxHashMap<ValueId, Vec<CutEffect>>>,
    ) -> EffectResult {
        let reachable = Reachable::analyze(values, blocks, arguments);
        let private_promises = promises::unexposed(values, blocks);
        for value in reachable.placed(blocks) {
            let op = &values[value.0 as usize];
            if let Some(effects) = placed_effects.and_then(|effects| effects.get(&value)) {
                for effect in effects {
                    match effect {
                        CutEffect::Write(global) => {
                            self.write(*global, op.origin.location);
                        }
                        CutEffect::Register(callback) => {
                            self.closure(probe, *callback, false, op.origin.location)?;
                        }
                        CutEffect::Region(statement) => {
                            let result = self.visit_opaque(probe, *statement);
                            self.region_result(result, probe.location(*statement))?;
                        }
                        CutEffect::Host(call) => self.host_call(probe, call)?,
                    }
                }
            }
            match &op.kind {
                OpKind::GlobalSet { global, .. } => {
                    self.write(*global, op.origin.location);
                }
                OpKind::Call {
                    callee: Callee::External(name),
                    args,
                    ..
                } if runtime::settles_private_promise(name)
                    && args
                        .first()
                        .is_some_and(|result| private_promises.contains(result)) => {}
                OpKind::Call { callee, args, .. } => {
                    self.call(
                        probe,
                        callee,
                        op.origin.location,
                        args.first().map(|arg| &values[arg.0 as usize].ty),
                        args.iter().map(|&arg| reachable.value(arg)),
                    )?;
                }
                OpKind::Yield { .. }
                | OpKind::Suspend { .. }
                | OpKind::PromiseSubscribe { .. }
                | OpKind::DelegateInvoke { .. } => {
                    return Err(Fallback::new(op.origin.location, "an invocation that can suspend or delegate"));
                }
                // The driver observes the module after microtasks have run.
                // The unsplit HIR keeps await success in this block and
                // reachability follows the rejection into its handler.
                OpKind::Await { .. }
                // Accessor dispatch is already a Call, including on an
                // erased receiver. A checked array load can stop but does
                // not call a getter or write a module binding.
                | OpKind::FieldSet { .. }
                | OpKind::OpenFieldSet { .. }
                | OpKind::ArrayGet { .. }
                | OpKind::ArraySet { .. }
                | OpKind::ViewOfClass { .. }
                | OpKind::CellReady { .. } => {}
                _ if !crate::hir::dce::has_effects(op) => {}
                _ => return Err(Fallback::new(op.origin.location, format!("unclassified operation {:?}", op.kind))),
            }
        }
        Ok(())
    }

    fn call(
        &mut self,
        probe: &FuncBuilder,
        callee: &Callee,
        site: Location,
        receiver: Option<&HirType>,
        arguments: impl Iterator<Item = Option<Literal>>,
    ) -> EffectResult {
        let closure = match receiver {
            Some(HirType::Managed(ManagedType::Object(ty))) if is_closure_type(*ty) => {
                Some(closure_index(*ty))
            }
            _ => None,
        };
        let unresolved = || Fallback::new(site, format!("unresolved replay dispatch {callee:?}"));
        match callee {
            Callee::Direct(name) => {
                if let Some(func) = self
                    .lowered
                    .program
                    .funcs
                    .iter()
                    .find(|func| &func.name == name)
                {
                    if let Some(arguments) = self.new_call_inputs(name, func, arguments) {
                        self.function(probe, func, &arguments, None)?;
                    }
                    return Ok(());
                }
                if let Some(source) = self.lowered.refused_bodies.get(name) {
                    let source = source.as_ref().ok_or_else(unresolved)?;
                    if self.refused_bodies.insert(name.clone()) {
                        self.refused_body(probe, source)?;
                    }
                    return Ok(());
                }
                let index = closure.ok_or_else(unresolved)?;
                let info = self.shared.closures.get(index).ok_or_else(unresolved)?;
                let (entry, raises) = super::without_the_raising_suffix(name);
                if entry != closure_body_name(index, info.reads_this)
                    && entry != closure_names(index).1
                {
                    return Err(unresolved());
                }
                self.closure(
                    probe,
                    RegisteredCallback {
                        index,
                        registry: None,
                    },
                    !raises.is_empty(),
                    site,
                )
            }
            Callee::Closure { slot }
                if closure.is_some()
                    && (Some(*slot) == probe.hierarchy.erased_call_slot
                        || Some(*slot) == probe.hierarchy.raising_call_slot) =>
            {
                self.closure(
                    probe,
                    RegisteredCallback {
                        index: closure.ok_or_else(unresolved)?,
                        registry: None,
                    },
                    Some(*slot) == probe.hierarchy.raising_call_slot,
                    site,
                )
            }
            // A refusal stub is a missing source operation, even though its
            // implementation does not write program storage.
            Callee::External(name) if name == "nts_refused" => Err(unresolved()),
            // Pending-raise plumbing and the terminal lowering of a source
            // throw do not write module bindings. The probe separately places
            // the handler that would receive the throw from the ordinary call.
            Callee::External(name)
                if runtime::cannot_write_authored_bindings(name)
                    || crate::hir::dce::unused_runtime_result_is_inert(name)
                    || self.writes_only_array_storage(probe, name) =>
            {
                Ok(())
            }
            Callee::Native(_) => self.native_host_call(probe, site),
            Callee::Closure { .. } if closure.is_none() => self.typed_closure_call(probe, site),
            Callee::Closure { .. } | Callee::External(_) | Callee::Virtual { .. } => {
                Err(unresolved())
            }
        }
    }

    fn new_call_inputs(
        &mut self,
        name: &str,
        function: &Func,
        arguments: impl Iterator<Item = Option<Literal>>,
    ) -> Option<Vec<Option<Literal>>> {
        let arguments: Vec<_> = arguments.collect();
        let arguments = if arguments.len() == function.params.len() {
            arguments
        } else {
            vec![None; function.params.len()]
        };
        match self.calls.entry(name.to_owned()) {
            std::collections::hash_map::Entry::Vacant(slot) => {
                slot.insert(arguments.clone());
                Some(arguments)
            }
            std::collections::hash_map::Entry::Occupied(mut slot) => {
                // A recursive or second call can widen the effect context.
                // Publish the join before visiting the body so each position
                // widens at most once, even across a cycle of calls.
                let known = slot.get_mut();
                let mut changed = false;
                for (earlier, argument) in known.iter_mut().zip(arguments) {
                    if earlier.is_some() && *earlier != argument {
                        *earlier = None;
                        changed = true;
                    }
                }
                changed.then(|| known.clone())
            }
        }
    }

    fn function(
        &mut self,
        probe: &FuncBuilder,
        func: &Func,
        arguments: &[Option<Literal>],
        placed_effects: Option<&FxHashMap<ValueId, Vec<CutEffect>>>,
    ) -> EffectResult {
        if func.blocks.is_empty() {
            return Err(Fallback::new(
                func.origin.location,
                "replay target has no body",
            ));
        }
        self.body(probe, &func.values, &func.blocks, arguments, placed_effects)
    }

    fn refused_body(&mut self, caller: &FuncBuilder, source: &RefusedBody) -> EffectResult {
        let declaration = source.body.declaration();
        let shared = self.shared;
        self.replay_authored(
            declaration,
            |mode| Self::refused_probe(shared, caller, source, mode),
            |probe| source.body.lower(probe),
        )
    }

    fn refused_probe<'b>(
        shared: &'b Shared,
        caller: &FuncBuilder<'b>,
        source: &RefusedBody,
        mode: CutProbe,
    ) -> FuncBuilder<'b> {
        let mut probe = shared.builder(caller.snapshot, caller.foreign, source.copy.clone());
        probe.cut_probe = mode;
        probe.retyped_symbols.clone_from(&source.retyped_symbols);
        probe.member_retyped.clone_from(&source.member_retyped);
        probe
    }

    fn closure(
        &mut self,
        caller: &FuncBuilder,
        callback: RegisteredCallback,
        raises: bool,
        site: Location,
    ) -> EffectResult {
        if !self.closures.insert((callback, raises)) {
            return Ok(());
        }
        let RegisteredCallback { index, registry } = callback;
        let info = self
            .shared
            .closures
            .get(index)
            .ok_or_else(|| Fallback::new(site, "unresolved callback index"))?;
        // A function or method used as a value has a forwarding body. Lower
        // that call and resolve its target through the same walk as a call
        // written in an authored body.
        if !(info.source.has_authored_captures() || info.source.wraps()) {
            return Err(Fallback::new(
                caller.location(info.node),
                "unresolved synthesized callback",
            ));
        }
        let shared = self.shared;
        if info.source.has_authored_captures() {
            return self.replay_authored(
                info.node,
                |mode| {
                    let mut probe =
                        shared.builder(caller.snapshot, caller.foreign, closure_copy(info, raises));
                    probe.cut_probe = mode;
                    probe.probed_finalizer_input =
                        registry.and_then(|site| probe.cut_finalizer_input(site, info.node));
                    probe.retyped_symbols =
                        closure_aliases(caller.snapshot, &shared.closures, index);
                    probe
                },
                |probe| probe.lower_closure(index, info),
            );
        }
        let mut probe = shared.builder(caller.snapshot, caller.foreign, closure_copy(info, raises));
        probe.cut_probe = CutProbe::Collect;
        match probe.lower_closure(index, info) {
            Ok(function) => self.function(&probe, &function, &[], Some(&probe.probed_cut_effects)),
            Err(error) => Err(Fallback::new(error.primary, error.message)),
        }
    }

    /// Retry a terminal statement in a fresh builder. Since there is no
    /// continuation in the body, it cannot observe locals from the region.
    /// Other refusals widen to the body, including parameter defaults.
    fn replay_authored<'b>(
        &mut self,
        declaration: NodeId,
        build: impl Fn(CutProbe) -> FuncBuilder<'b>,
        lower: impl Fn(&mut FuncBuilder<'b>) -> Result<Func, Diagnostic>,
    ) -> EffectResult {
        let mut probe = build(CutProbe::Collect);
        let error = match lower(&mut probe) {
            Ok(function) => {
                return self.function(&probe, &function, &[], Some(&probe.probed_cut_effects));
            }
            Err(error) => error,
        };
        if let Some(statement) = probe.terminal_cut_statement(declaration) {
            let mut retry = build(CutProbe::Opaque(statement));
            if let Ok(function) = lower(&mut retry) {
                self.label(
                    probe.location(statement),
                    format!("opaque replay statement: {}", error.message),
                );
                return self.function(&retry, &function, &[], Some(&retry.probed_cut_effects));
            }
        }
        self.label(
            probe.location(declaration),
            format!(
                "opaque replay widened to enclosing authored body: {}",
                error.message
            ),
        );
        let region = build(CutProbe::Collect);
        let result = self.visit_authored_region(&region, declaration);
        self.region_result(result, probe.location(declaration))
    }
}

impl FuncBuilder<'_> {
    /// A module lexical cell holding one authored callable identity whenever
    /// it is initialized. Resolve the cell's assignment before requiring its
    /// closure ABI. The ordinary entry still refuses any unsupported storage.
    pub(super) fn probe_module_closure_call(
        &mut self,
        site: super::CallSite,
    ) -> Option<Result<ValueId, Diagnostic>> {
        if !self.is_a_statement(site.id) {
            return None;
        }
        let symbol = self.denoted_symbol(self.reference_start(site.callee)?);
        let [declaration] = self.snapshot.symbols[symbol.0 as usize]
            .declarations
            .as_slice()
        else {
            return None;
        };
        let [Some(name), _, _, None] = self.child_slots::<4>(*declaration)? else {
            return None;
        };
        if self.kind_of(*declaration) != Some(syntax::VARIABLE_DECLARATION)
            || self.declaration_kind(*declaration) != VariableKind::Let
            || !self.is_module_scope(*declaration)
            || self.node(*declaration).flags & syntax::NODE_FLAGS_AMBIENT != 0
        {
            return None;
        }
        let mut writes = self
            .snapshot
            .mentions_of(symbol)
            .iter()
            .copied()
            .filter(|&usage| usage != name && self.writes_value_at(usage));
        let assignment = self.through_assertions(self.assigned_value(writes.next()?)?);
        if writes.next().is_some()
            || !matches!(
                self.kind_of(assignment),
                Some(syntax::ARROW_FUNCTION | syntax::FUNCTION_EXPRESSION)
            )
        {
            return None;
        }
        let index = self.capture_index(assignment, ClosureSource::has_authored_captures)?;
        let arguments = site.arguments(self);
        let parameters = super::parameters_of(self, assignment);
        if arguments.len() != parameters.len()
            || arguments
                .iter()
                .any(|&arg| self.kind_of(arg) == Some(syntax::SPREAD_ELEMENT))
            || parameters.into_iter().any(|param| {
                self.default_of(param).is_some()
                    || self
                        .children(param)
                        .into_iter()
                        .any(|part| self.kind_of(part) == Some(syntax::DOT_DOT_DOT_TOKEN))
            })
        {
            return None;
        }
        Some((|| {
            self.check_initialized(site.callee, symbol.0)?;
            for argument in arguments {
                self.lower_for_its_effects(argument)?;
            }
            let ty = HirType::Managed(ManagedType::Object(super::closure_type(index)));
            let closure = self.unknown_cut_value(site.callee, ty);
            let info = &self.closures[index];
            let callee = Callee::Direct(closure_body_name(index, info.reads_this));
            let origin = self.origin(site.id);
            let call = self.push(
                OpKind::Call {
                    callee,
                    args: vec![closure],
                    frame: None,
                },
                HirType::Erased,
                origin.clone(),
            );
            if self.a_handler_in_this_function_would_catch() {
                self.emit_the_raise_test(&origin);
            }
            Ok(call)
        })())
    }

    pub(super) fn probing_cut_writes(&self) -> bool {
        self.cut_probe != CutProbe::Ordinary
    }

    pub(super) fn place_opaque_cut_statement(&mut self, statement: NodeId) -> bool {
        if self.cut_probe != CutProbe::Opaque(statement) {
            return false;
        }
        self.place_cut_effects(statement, vec![CutEffect::Region(statement)]);
        true
    }

    fn terminal_cut_statement(&self, declaration: NodeId) -> Option<NodeId> {
        let statement = self.cut_failed_statement?;
        if !matches!(
            self.kind_of(statement),
            Some(
                syntax::EXPRESSION_STATEMENT | syntax::FOR_OF_STATEMENT | syntax::FOR_IN_STATEMENT
            )
        ) {
            return None;
        }
        let block = self.syntactic_parent(statement)?;
        (self.kind_of(block) == Some(syntax::BLOCK)
            && self.syntactic_parent(block) == Some(declaration)
            && self.children(block).last() == Some(&statement))
        .then_some(statement)
    }

    /// An abstract input to the isolated replay. It contributes no literal
    /// facts, and the builder's HIR is discarded after the write proof.
    pub(super) fn unknown_cut_value(&mut self, at: NodeId, ty: HirType) -> ValueId {
        self.push(self.unknown_cut_operand(), ty, self.origin(at))
    }

    pub(super) fn unknown_cut_operand(&self) -> OpKind {
        debug_assert!(self.probing_cut_writes());
        OpKind::Param(u32::MAX)
    }

    /// Resolve a callable operand before placing the operation that may
    /// register it for a later invocation.
    pub(super) fn cut_callback(
        &mut self,
        at: NodeId,
        registry: Option<NodeId>,
    ) -> Result<RegisteredCallback, Diagnostic> {
        debug_assert!(self.probing_cut_writes());
        let literal = self.through_assertions(at);
        if matches!(
            self.kind_of(literal),
            Some(syntax::ARROW_FUNCTION | syntax::FUNCTION_EXPRESSION)
        ) && let Some(index) = self.capture_index(literal, ClosureSource::has_authored_captures)
        {
            return Ok(RegisteredCallback { index, registry });
        }
        let value = self.lower_expression(at)?;
        match self.values[value.0 as usize].ty {
            HirType::Managed(ManagedType::Object(ty)) if is_closure_type(ty) => {
                Ok(RegisteredCallback {
                    index: closure_index(ty),
                    registry,
                })
            }
            _ => Err(self.unsupported(at, "a registered callback of unresolved identity")),
        }
    }

    /// An operation without an executable representation still occupies a
    /// place in the replay HIR. Attach its effects to that operation after
    /// lowering its operands so the ordinary reachability walk sees them.
    pub(super) fn place_cut_effects(&mut self, at: NodeId, effects: Vec<CutEffect>) {
        if !effects.is_empty() {
            let operation = self.unknown_cut_value(at, HirType::Erased);
            self.probed_cut_effects.insert(operation, effects);
        }
    }

    pub(super) fn probe_registry_unregistration(
        &mut self,
        site: super::CallSite,
    ) -> Option<Result<ValueId, Diagnostic>> {
        let (receiver, method) = self.member_access(site.callee)?;
        if method != "unregister" {
            return None;
        }
        let registry = self.cut_const_initializer(receiver)?;
        self.cut_closed_registry(registry)?;
        let arguments = site.arguments(self);
        let &[argument] = arguments.as_slice() else {
            return None;
        };
        if self.kind_of(argument) == Some(syntax::SPREAD_ELEMENT) {
            return None;
        }
        Some((|| {
            self.lower_for_its_effects(receiver)?;
            self.evaluate_selected_member_key(site.callee)?;
            self.lower_expression(argument)?;
            if self.a_handler_in_this_function_would_catch() {
                self.emit_the_raise_test(&self.origin(site.id));
            }
            Ok(self.unknown_cut_value(site.id, HirType::Bool))
        })())
    }

    fn cut_closed_registry(&self, registry: NodeId) -> Option<Vec<NodeId>> {
        let constructor = self.invocation(registry)?;
        if !constructor.construct
            || self.cut_unpublished_intrinsic(constructor.callee)?.as_str()
                != "FinalizationRegistry"
        {
            return None;
        }
        let declaration = self.syntactic_parent(registry)?;
        let [Some(name), _, _, Some(initializer)] = self.child_slots::<4>(declaration)? else {
            return None;
        };
        if self.kind_of(declaration) != Some(syntax::VARIABLE_DECLARATION)
            || self.declaration_kind(declaration) != VariableKind::Const
            || initializer != registry
        {
            return None;
        }
        let symbol = self.node(name).symbol?;
        if self.snapshot.modules.iter().any(|module| {
            module
                .exports
                .iter()
                .any(|(_, exported)| self.denoted_symbol(*exported) == symbol)
        }) {
            return None;
        }
        let mut registered = Vec::new();
        for &usage in self.snapshot.mentions_of(symbol) {
            if usage == name || usage == declaration {
                continue;
            }
            let access = self.syntactic_parent(usage)?;
            let (receiver, method) = self.member_access(access)?;
            let call = self.call_site(self.syntactic_parent(access)?)?;
            if receiver != usage
                || call.callee != access
                || call.optional
                || self.member_reference(access)?.optional
            {
                return None;
            }
            match method.as_str() {
                "register" => {
                    let arguments = call.arguments(self);
                    if arguments
                        .iter()
                        .any(|&arg| self.kind_of(arg) == Some(syntax::SPREAD_ELEMENT))
                    {
                        return None;
                    }
                    registered.push(*arguments.get(1)?);
                }
                "unregister" => {}
                _ => return None,
            }
        }
        Some(registered)
    }

    fn cut_finalizer_input(&self, registry: NodeId, callback: NodeId) -> Option<FinalizerInput> {
        let registered = self.cut_closed_registry(registry)?;
        let parameters = super::parameters_of(self, callback);
        let &[parameter] = parameters.as_slice() else {
            return None;
        };
        let name = self.name_node(parameter)?;
        let symbol = self.reference_start(name)?;
        if registered.is_empty()
            || self.default_of(parameter).is_some()
            || self
                .children(parameter)
                .into_iter()
                .any(|node| self.kind_of(node) == Some(syntax::DOT_DOT_DOT_TOKEN))
        {
            return None;
        }
        // The freshly made held value stays in the registry and its callback.
        // The callback may read its fields, but cannot publish or change the
        // record, including by making it the receiver of an authored method.
        for &usage in self.snapshot.mentions_of(symbol) {
            if usage == name || usage == parameter {
                continue;
            }
            let at = self.syntactic_parent(usage)?;
            let access = self.member_reference(at)?;
            let consumer = self.operand_parent(at)?;
            if access.receiver != usage
                || access.optional
                || access.indexed
                || self.writes_value_at(at)
                || self.kind_of(consumer) == Some(syntax::DELETE_EXPRESSION)
                || self
                    .invocation(consumer)
                    .is_some_and(|site| site.callee == at)
            {
                return None;
            }
        }
        Some(FinalizerInput { symbol, registered })
    }

    /// Resolve a data read from the fresh record passed to the closed
    /// registry. No backend layout or asserted parameter type supplies this
    /// fact. A missing field or accessor keeps the read on its ordinary route.
    pub(super) fn cut_finalizer_members(&self, at: NodeId) -> Option<Vec<NodeId>> {
        let input = self.probed_finalizer_input.as_ref()?;
        let (receiver, key) = self.member_access_key(at)?;
        if self.reference_start(receiver) != Some(input.symbol) {
            return None;
        }
        input
            .registered
            .iter()
            .map(|&registered| {
                let record = self.through_assertions(registered);
                if self.kind_of(record) != Some(syntax::OBJECT_LITERAL_EXPRESSION) {
                    return None;
                }
                let mut value = None;
                for property in self.children(record) {
                    if self.kind_of(self.name_node(property)?)
                        == Some(syntax::COMPUTED_PROPERTY_NAME)
                    {
                        return None;
                    }
                    let name = self.member_key(property)?;
                    match self.kind_of(property) {
                        Some(syntax::PROPERTY_ASSIGNMENT) => {
                            let children = self.children(property);
                            let [_, field] = children.as_slice() else {
                                return None;
                            };
                            if name == key && !name.is_name("__proto__") {
                                value = Some(*field);
                            }
                        }
                        Some(syntax::SHORTHAND_PROPERTY_ASSIGNMENT) => {
                            if name == key {
                                value = self.name_node(property);
                            }
                        }
                        _ => return None,
                    }
                }
                value
            })
            .collect()
    }

    /// Find what a constant reference actually holds, including an import
    /// or const alias. The type of a reference can't authenticate its value.
    pub(super) fn cut_const_initializer(&self, at: NodeId) -> Option<NodeId> {
        let reference = self.referenced_value(at)?;
        let &[declaration] = self.snapshot.symbols[reference.symbol.0 as usize]
            .declarations
            .as_slice()
        else {
            return None;
        };
        if self.kind_of(declaration) != Some(syntax::VARIABLE_DECLARATION)
            || self.declaration_kind(declaration) != VariableKind::Const
        {
            return None;
        }
        let [_, _, _, initializer] = self.child_slots::<4>(declaration)?;
        Some(self.through_assertions(initializer?))
    }

    fn probe_discarded_lexical_read(&mut self, at: NodeId) -> Option<Result<(), Diagnostic>> {
        let symbol = self.denoted_symbol(self.reference_start(at)?);
        let [declaration] = self.snapshot.symbols[symbol.0 as usize]
            .declarations
            .as_slice()
        else {
            return None;
        };
        // A source lexical cell has no property lookup. Its value need not
        // have a layout when the only effect of reading it is the TDZ test.
        if self.kind_of(*declaration) != Some(syntax::VARIABLE_DECLARATION)
            || !self.is_module_scope(*declaration)
            || !matches!(
                self.declaration_kind(*declaration),
                VariableKind::Let | VariableKind::Const
            )
            || self.node(*declaration).flags & syntax::NODE_FLAGS_AMBIENT != 0
        {
            return None;
        }
        Some(self.check_initialized(at, symbol.0))
    }

    /// A numeric update on an authenticated typed array writes its element.
    /// The receiver, index and operand still run through regular lowering.
    pub(super) fn probe_numeric_element_update(
        &mut self,
        at: NodeId,
        target: NodeId,
        source: NodeId,
    ) -> Option<Result<ValueId, Diagnostic>> {
        let target = self.through_assertions(target);
        if !self.probing_cut_writes()
            || self.kind_of(target) != Some(syntax::ELEMENT_ACCESS_EXPRESSION)
        {
            return None;
        }
        let parts = self.children(target);
        let &[receiver, index] = parts.as_slice() else {
            return None;
        };
        let allocation = self.cut_const_initializer(receiver).unwrap_or(receiver);
        let new = self.invocation(allocation).filter(|site| site.construct)?;
        let global = self.checked_global_reference(new.callee)?;
        if global.library != Library::Es
            || crate::hir::builtin::typed_array_element(&global.name).is_none()
        {
            return None;
        }
        Some((|| {
            self.lower_for_its_effects(receiver)?;
            self.cut_numeric_operand(index)?;
            let value = self.cut_numeric_operand(source)?;
            Ok(self.unknown_cut_value(at, self.values[value.0 as usize].ty.clone()))
        })())
    }

    fn cut_numeric_operand(&mut self, at: NodeId) -> Result<ValueId, Diagnostic> {
        let value = self.lower_expression(at)?;
        match self.values[value.0 as usize].ty {
            HirType::Float { .. } | HirType::Int { .. } | HirType::BigInt => Ok(value),
            _ => Err(self.unsupported(at, "a numeric update with unresolved conversion effects")),
        }
    }

    /// Writing an own data property of a freshly made object cannot invoke
    /// an inherited setter. Continue through ordinary lowering when the
    /// actual property might dispatch instead.
    pub(super) fn probe_own_data_store(
        &mut self,
        target: NodeId,
        source: NodeId,
    ) -> Option<Result<ValueId, Diagnostic>> {
        if !self.probing_cut_writes() {
            return None;
        }
        let target = self.through_assertions(target);
        let (receiver, key) = self.member_access_key(target)?;
        if let Some(HirType::Managed(ManagedType::Object(face))) = self.type_of(receiver)
            && self.static_class_reference(receiver).is_none()
            && self.cut_data_property(face, &key)
        {
            return Some((|| {
                self.lower_expression(receiver)?;
                self.evaluate_selected_member_key(target)?;
                self.lower_for_its_effects(source)?;
                if self.a_handler_in_this_function_would_catch() {
                    self.emit_the_raise_test(&self.origin(target));
                }
                let ty = self.type_of(source).unwrap_or(HirType::Erased);
                Ok(self.unknown_cut_value(source, ty))
            })());
        }
        let object = self.through_assertions(receiver);
        if self.kind_of(object) != Some(syntax::OBJECT_LITERAL_EXPRESSION) {
            return self.probe_function_data_store(target, receiver, &key, source);
        }
        let mut own_data = false;
        for member in self.children(object) {
            let member_key = self.member_key(member)?;
            if member_key == key {
                own_data = matches!(
                    self.kind_of(member),
                    Some(syntax::PROPERTY_ASSIGNMENT | syntax::SHORTHAND_PROPERTY_ASSIGNMENT)
                );
            }
        }
        if !own_data || key.is_name("__proto__") {
            return None;
        }
        Some((|| {
            self.lower_for_its_effects(receiver)?;
            self.evaluate_selected_member_key(target)?;
            self.lower_expression(source)
        })())
    }

    pub(super) fn resolved_cut_writes(&self, shared: &Shared, lowered: &Lowered) -> CutWrites {
        debug_assert!(self.probing_cut_writes());
        let mut effects = Effects::new(shared, lowered);
        let blocks: Vec<_> = self
            .blocks
            .iter()
            .map(|block| crate::hir::Block {
                params: block.params.clone(),
                ops: block.ops.clone(),
                terminator: block
                    .terminator
                    .clone()
                    .unwrap_or(crate::hir::Terminator::Unreachable),
            })
            .collect();
        let result = effects.body(
            self,
            &self.values,
            &blocks,
            &[],
            Some(&self.probed_cut_effects),
        );
        effects.finish(result)
    }

    pub(super) fn opaque_module_cut_writes(
        &self,
        shared: &Shared,
        lowered: &Lowered,
        statement: NodeId,
        error: &Diagnostic,
    ) -> CutWrites {
        let mut effects = Effects::new(shared, lowered);
        effects.label(
            self.location(statement),
            format!("opaque replay module statement: {}", error.message),
        );
        let result = effects.visit_opaque(self, statement);
        let result = effects.region_result(result, self.location(statement));
        effects.finish(result)
    }

    /// A discarded comma has two effect operands. The builtin owners decide
    /// whether a discarded invocation needs any effects beyond its operands.
    pub(super) fn probe_discarded_cut_expression(
        &mut self,
        at: NodeId,
    ) -> Option<Result<(), Diagnostic>> {
        let at = self.through_assertions(at);
        if self.kind_of(at) == Some(syntax::BINARY_EXPRESSION)
            && let [left, operator, right] = self.children(at).as_slice()
            && self.kind_of(*operator) == Some(syntax::COMMA_TOKEN)
        {
            return Some(
                self.lower_for_its_effects(*left)
                    .and_then(|()| self.lower_for_its_effects(*right)),
            );
        }
        self.probe_discarded_lexical_read(at)
            .or_else(|| self.discard_unrepresented_builtin_construction(at))
            .or_else(|| self.discard_ordinary_reflection(at))
            .or_else(|| self.ordinary_prototype_member_effects(at))
            .or_else(|| self.discard_proven_data_literal(at))
            .or_else(|| self.discard_descriptor_flag_assignment(at))
    }

    /// Even the conservative census can disregard a handler that no
    /// execution can enter, including after an earlier lowering failure.
    fn in_unreachable_handler(&self, at: NodeId) -> bool {
        std::iter::successors(self.node(at).parent, |&parent| self.node(parent).parent).any(
            |parent| {
                self.kind_of(parent) == Some(syntax::CATCH_CLAUSE)
                    && self.node(parent).parent.is_some_and(|guarded| {
                        self.kind_of(guarded) == Some(syntax::TRY_STATEMENT)
                            && self
                                .children(guarded)
                                .first()
                                .is_some_and(|&body| self.an_empty_try_body(body))
                    })
            },
        )
    }

    fn all_cut_writes(&self) -> Vec<u32> {
        let mut written = FxHashSet::default();
        let mut unresolved_keys = FxHashSet::<Option<PropertyKey>>::default();
        for (index, _) in self.snapshot.nodes.iter().enumerate() {
            let at = NodeId(u32::try_from(index).unwrap_or(u32::MAX));
            if self.kind_of(at) == Some(syntax::CALL_EXPRESSION) && !self.in_unreachable_handler(at)
            {
                self.census_reflection_writes(at, |global| {
                    written.insert(global);
                });
            }
            if let Some(target) = self.written_target(at).or_else(|| {
                matches!(
                    self.kind_of(at),
                    Some(
                        syntax::FOR_IN_STATEMENT
                            | syntax::FOR_OF_STATEMENT
                            | syntax::DELETE_EXPRESSION
                    )
                )
                .then(|| {
                    self.children(at)
                        .into_iter()
                        .find(|&part| self.kind_of(part) != Some(syntax::AWAIT_KEYWORD))
                })
                .flatten()
            }) && !self.in_unreachable_handler(at)
            {
                self.visit_assignment_targets(target, &mut |leaf| {
                    if let Some(global) = self.cut_destination(leaf) {
                        written.insert(global);
                    } else if self.member_reference(leaf).is_some() {
                        unresolved_keys.insert(self.member_access_key(leaf).map(|(_, key)| key));
                    }
                    if self.kind_of(leaf) == Some(syntax::SHORTHAND_PROPERTY_ASSIGNMENT)
                        && let Some(name) = self
                            .name_node(leaf)
                            .and_then(|name| self.literal_name(name))
                    {
                        // Shorthand carries a property symbol, even on an
                        // assignment. Without lexical bindings, keep all
                        // matching globals rather than assuming it is local.
                        written.extend(self.module.variables.iter().filter_map(
                            |(&symbol, &global)| {
                                self.snapshot.symbols[symbol as usize]
                                    .name
                                    .is_name(&name)
                                    .then_some(global)
                            },
                        ));
                    }
                });
            }
        }
        for (&site, disposition) in &self.module.initializers {
            if let super::module_bindings::EvaluationDisposition::Deferred(
                super::module_bindings::InitializerTarget::Global(global),
            ) = *disposition
                && initialization::lowered_owner(self, site).is_some()
                && !self.in_unreachable_handler(site)
            {
                written.insert(global);
            }
        }
        if !unresolved_keys.is_empty() {
            for (&symbol, &global) in &self.module.variables {
                if is_static_member_symbol(self.snapshot, SymbolId(symbol))
                    && self.snapshot.symbols[symbol as usize]
                        .declarations
                        .iter()
                        .any(|&site| {
                            unresolved_keys.contains(&None)
                                || unresolved_keys.contains(&self.member_key(site))
                        })
                {
                    written.insert(global);
                }
            }
        }
        let mut written: Vec<_> = written.into_iter().collect();
        written.sort_unstable();
        written
    }

    fn cut_destination(&self, target: NodeId) -> Option<u32> {
        if let Some(symbol) = self.assignment_target_binding(target) {
            return self.module.variables.get(&symbol).copied();
        }
        let member = self.member_reference(target)?;
        if let Some(Ok(global)) = self.static_field_destination(target, member.key) {
            return Some(global);
        }
        // The census must also retain a possible slot if the property's
        // runtime receiver cannot be lowered.
        let symbol = self.access_member_symbol(target, member.key)?;
        is_static_member_symbol(self.snapshot, symbol)
            .then(|| self.module.variables.get(&symbol.0).copied())
            .flatten()
    }
}
