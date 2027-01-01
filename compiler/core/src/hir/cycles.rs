//! Cycle analysis without expanding every structural-prefix pair.
//!
//! Layout nodes follow reference fields. Slot nodes follow what their type can
//! hold (bases, explicit casts, structural prefixes for records, every
//! callable for a callable, and what an `Unerase` can produce) and then the
//! held layout. Keeping these two steps separate
//! matters: an empty layout cannot start a cycle, but an empty typed view can
//! hold an object that can.
//!
//! # A promise leads to its reactions
//!
//! A promise holds its payload and, while it is pending, a list of reactions,
//! each holding its state: the frame of an `async` function suspended on it,
//! or the closure passed to `then`, `catch` or `finally`. A frame awaiting a
//! promise keeps it in its `awaited` slot, and a reaction that reads the
//! settled value captures its promise, so both are cycles through the
//! runtime's own objects that only the collector can free. Every promise
//! therefore reaches one node, the program's **reactions**, which reaches the
//! slot of each layout a `Suspend` or `PromiseSubscribe` subscribes
//! ([`super::SlotSources::reactions`]). Only those: a type holding a promise is
//! cyclic only when one of the program's own reactions leads back to it.
//!
//! One node rather than one per promise element type, because the element type
//! is not a fact about which promise a slot holds. Every frame's `awaited`
//! slot is a `Promise<void>` storing whatever it awaits, and the runtime moves
//! reactions across promise types: an adoption (`return g()` in an `async`
//! function, a resolve with a promise) hangs the outer promise on the inner's
//! list, and `Promise.all` hangs its `Promise<T[]>` on each `Promise<T>`. Those
//! internal reactions lead only to promises -- this node again -- and to
//! payloads the source promise reaches already, so they add no edge here. What
//! would narrow the node is a typed `awaited` slot (one per element type the
//! frame awaits) and a model of those moves; with both, a promise could reach
//! only the reactions subscribed to promises of its own type.
//!
//! # What a release can give up
//!
//! The same graph answers a second question: whether giving up a reference
//! can free a foreign handle. Freeing an object gives up what its fields hold
//! (`nts_free` calls `nts_give_up_foreign`), and a foreign release can enter
//! program code synchronously. So a release can run program code when some
//! layout it can lead to -- through what a slot holds and where fields lead,
//! exactly the edges a cycle follows -- has a field that holds a handle or an
//! erased value, which is the question a C descriptor's `release_foreign`
//! answers for one layout. See [`ForeignReleases`].

use super::{
    Callee, Cycles, Field, Func, HirType, ManagedType, Op, OpKind, Program, Terminator, ValueId,
    is_closure_type, native, reachable, runtime, strongly_connected,
    tables::{self, SlotRole},
};
use nts_semantic_schema::{PropertyKey, TypeId};
use rustc_hash::{FxHashMap, FxHashSet};

#[derive(Default)]
pub(super) struct ErasedSources<'a> {
    pub(super) types: FxHashSet<&'a HirType>,
    pub(super) opaque: bool,
    /// Typed promise settlements, which become sources only when a
    /// fulfilment is read erased.
    fulfilled: Deferred<'a>,
    /// Types erased only to be raised past every handler (`nts_uncaught`),
    /// which become sources only when the program takes a raised value.
    raised: Deferred<'a>,
    pub(super) boundary: FxHashSet<&'a HirType>,
    native_callbacks: bool,
}

/// Erased sources that count only once the program reads them back.
#[derive(Default)]
struct Deferred<'a> {
    types: FxHashSet<&'a HirType>,
    read: bool,
}

fn has_erased_payload(ty: &HirType) -> bool {
    match ty {
        HirType::Erased => true,
        HirType::PossiblyUndefined(payload)
        | HirType::Managed(
            ManagedType::Array(payload)
            | ManagedType::View(payload)
            | ManagedType::Set(payload)
            | ManagedType::Promise(payload),
        ) => has_erased_payload(payload),
        HirType::Managed(ManagedType::Map(key, value) | ManagedType::Table(key, value)) => {
            has_erased_payload(key) || has_erased_payload(value)
        }
        _ => false,
    }
}

/// Whether a helper answers a tag that is already held. Tagged array slots and
/// map entries hold theirs, and a tagged promise reason forwards one. Ordinary
/// conversion returns a primitive or forwards the receiver as its failure
/// signal. `WinRT` unboxes primitives, strings, their arrays and COM handles,
/// which do not own compiled closure references.
fn forwards_a_tag(name: &str) -> bool {
    matches!(
        name,
        "nts_promise_reason"
            | "nts_array_at_bool"
            | "nts_array_at_optional"
            | "nts_array_at_value"
            | "nts_array_hole_read_value"
            | "nts_array_pop_bool"
            | "nts_array_pop_optional"
            | "nts_array_pop_value"
            | "nts_array_shift_bool"
            | "nts_array_shift_optional"
            | "nts_array_shift_value"
            | "nts_to_primitive"
            | "nts_winrt_unbox"
    )
}

/// The collector also inventories functions that verification will refuse.
/// A malformed placed identity has no operation to contribute.
fn live_operations(func: &Func) -> impl Iterator<Item = (ValueId, &Op)> {
    func.blocks
        .iter()
        .flat_map(|block| block.ops.iter().copied())
        .filter_map(|id| func.values.get(id.0 as usize).map(|op| (id, op)))
}

impl<'a> ErasedSources<'a> {
    /// Every live operation of `func`, as [`Self::record`] reads one.
    pub(super) fn record_function(&mut self, func: &'a Func) {
        let raised = raised_only(func);
        for (id, op) in live_operations(func) {
            match &op.kind {
                OpKind::Erase { value, .. } if raised.contains(&id) => {
                    self.raised.types.insert(&func.value(*value).ty);
                }
                _ if raised.contains(&id) => {}
                _ => self.record(func, op),
            }
        }
    }

    fn record(&mut self, func: &'a Func, op: &'a Op) {
        let ty = |id| &func.value(id).ty;
        match &op.kind {
            OpKind::Erase { value, .. } => {
                self.types.insert(ty(*value));
            }
            OpKind::Convert(value) if has_erased_payload(&op.ty) && op.ty != *ty(*value) => {
                self.types.insert(ty(*value));
            }
            OpKind::Call {
                callee: Callee::External(name),
                args,
                ..
            } => {
                let table_role = tables::slot_role(name);
                match (name.as_str(), args.as_slice()) {
                    // These array reads can pack a typed slot into a tag.
                    ("nts_array_element" | "nts_array_at_element", [container, ..])
                        if op.ty == HirType::Erased =>
                    {
                        self.types.insert(ty(*container));
                    }
                    // A promise may be read in an erased view after a typed
                    // settlement. `all` hands its supplied array back, and
                    // `race`, adoption and rejection forwarding copy tags.
                    ("nts_promise_value", _) if op.ty == HirType::Erased => {
                        self.fulfilled.read = true;
                    }
                    (
                        "nts_promise_fulfill_tagged"
                        | "nts_promise_fulfill_reference"
                        | "nts_promise_all",
                        [_, payload, ..],
                    ) => {
                        self.fulfilled.types.insert(ty(*payload));
                        self.fulfilled.read |= has_erased_payload(&op.ty);
                    }
                    ("nts_promise_race", _) => self.fulfilled.read |= has_erased_payload(&op.ty),
                    ("nts_promise_adopt", [promise, ..]) => {
                        self.fulfilled.read |= has_erased_payload(ty(*promise));
                    }
                    ("nts_promise_reject", [_, reason, ..]) => {
                        self.types.insert(ty(*reason));
                    }
                    // A taken raise forwards the tag its raiser erased, which
                    // makes a value erased only to be raised a source: see
                    // `raised_only`.
                    ("nts_raise_take" | "nts_landing_thrown", _) => self.raised.read = true,
                    (name, _) if forwards_a_tag(name) => {}
                    // Both physical ABIs read existing slots. An f64 value
                    // has no reference, and the key's tag is still the tag
                    // supplied by the existing key writer.
                    _ if matches!(table_role, Some(SlotRole::Read { .. })) => {}
                    // Empty containers introduce no references. Copies and
                    // mutations carry tags already in a container or operand.
                    (
                        "nts_array_new"
                        | "nts_array_new_uninitialized"
                        | "nts_array_of_values"
                        | "nts_array_concat_value"
                        | "nts_array_fill_value"
                        | "nts_array_reverse_value"
                        | "nts_array_slice_value"
                        | "nts_array_splice_value"
                        | "nts_array_writable"
                        | "nts_map_extend"
                        | "nts_promise_new"
                        | "nts_promise_reference",
                        _,
                    ) if op.ty != HirType::Erased => {}
                    _ if op.ty != HirType::Erased
                        && matches!(
                            table_role,
                            Some(SlotRole::Allocate | SlotRole::Copy | SlotRole::Write { .. })
                        ) => {}
                    _ => {
                        self.opaque |= has_erased_payload(&op.ty);
                        if runtime::raising(name).is_none() {
                            self.native_callbacks = true;
                            self.boundary.extend(args.iter().map(|&arg| ty(arg)));
                            self.boundary.insert(&op.ty);
                            self.opaque |=
                                matches!(op.ty, HirType::Managed(ManagedType::Promise(_)));
                        }
                    }
                }
            }
            OpKind::Call {
                callee: Callee::Native(_),
                args,
                ..
            } => {
                self.native_callbacks = true;
                self.boundary.extend(args.iter().map(|&arg| ty(arg)));
                self.boundary.insert(&op.ty);
                self.opaque |= matches!(op.ty, HirType::Managed(ManagedType::Promise(_)));
            }
            OpKind::NativeLoad { .. } => {
                self.boundary.insert(&op.ty);
            }
            OpKind::NativeBridge { .. } => self.native_callbacks = true,
            _ => {}
        }
    }

    pub(super) fn finish(mut self, program: &'a Program) -> Self {
        for deferred in [&mut self.fulfilled, &mut self.raised] {
            if deferred.read {
                self.types.extend(deferred.types.drain());
            }
        }
        if !self.opaque {
            // The C library ABI and native callbacks may accept erased values
            // from outside. Closed executable entry parameters come from the
            // launcher. N-API's unknown conversion admits only primitives,
            // strings and boxed integers, but core also serves the C ABI.
            let roots = program.roots.as_ref().map_or(
                reachable::Roots::EveryExport,
                reachable::OwnedRoots::as_roots,
            );
            let mut entries: FxHashSet<_> =
                reachable::root_names(program, roots).into_iter().collect();
            if let reachable::Roots::Entry(names) = roots {
                for name in names {
                    entries.remove(name.as_str());
                }
            }
            if self.native_callbacks {
                entries.extend(reachable::callback_names(program));
            }
            for func in &program.funcs {
                if entries.contains(func.name.as_str()) {
                    self.boundary
                        .extend(func.params.iter().map(|param| &param.ty));
                    self.boundary.insert(&func.return_type);
                }
            }
        }
        self
    }
}

/// Erasures, taken raises and join parameters whose payload can only reach
/// `nts_uncaught`. Testing its tag or forwarding it to a terminal join keeps
/// its reference private. An ordinary use, such as storing or returning the
/// payload, exposes it.
pub(super) fn raised_only(func: &Func) -> FxHashSet<ValueId> {
    let mut raised: FxHashSet<ValueId> = live_operations(func)
        .filter_map(|(_, op)| match &op.kind {
            OpKind::Call {
                callee: Callee::External(name),
                args,
                ..
            } if name == "nts_uncaught" => args.first().copied(),
            _ => None,
        })
        .filter(|value| (value.0 as usize) < func.values.len())
        .collect();
    if raised.is_empty() {
        return raised;
    }

    let mut uses = Vec::new();
    let mut incoming = FxHashMap::default();
    if raised
        .iter()
        .any(|&value| matches!(func.value(value).kind, OpKind::BlockParam(_)))
    {
        incoming = raise_join_inputs(func, &mut uses);
        let mut pending: Vec<_> = raised.iter().copied().collect();
        while let Some(value) = pending.pop() {
            if let Some(args) = incoming.get(&value) {
                pending.extend(args.iter().copied().filter(|&arg| raised.insert(arg)));
            }
        }
        for (&param, args) in &incoming {
            if !raised.contains(&param) {
                uses.extend(args.iter().copied());
            }
        }
    } else {
        uses.extend(
            func.blocks
                .iter()
                .flat_map(|block| super::operands_of_terminator(&block.terminator)),
        );
    }

    for (_, op) in live_operations(func) {
        match &op.kind {
            OpKind::Call {
                callee: Callee::External(name),
                args,
                ..
            } if name == "nts_uncaught" => {
                uses.extend(args.iter().skip(1).copied());
            }
            OpKind::Retain(_) | OpKind::Release(_) | OpKind::TagOf { .. } => {}
            kind => uses.extend(super::operands_of(kind)),
        }
    }

    while let Some(value) = uses.pop() {
        if raised.remove(&value)
            && let Some(args) = incoming.get(&value)
        {
            uses.extend(args.iter().copied());
        }
    }
    raised.retain(
        |value| match func.values.get(value.0 as usize).map(|op| &op.kind) {
            Some(OpKind::Erase { .. } | OpKind::BlockParam(_)) => true,
            Some(OpKind::Call {
                callee: Callee::External(name),
                ..
            }) => matches!(name.as_str(), "nts_raise_take" | "nts_landing_thrown"),
            _ => false,
        },
    );
    raised
}

fn raise_join_inputs(func: &Func, uses: &mut Vec<ValueId>) -> FxHashMap<ValueId, Vec<ValueId>> {
    let mut incoming: FxHashMap<_, Vec<_>> = FxHashMap::default();
    for block in &func.blocks {
        match block.terminator {
            Terminator::Branch { cond, .. } => uses.push(cond),
            Terminator::Return(value) => uses.extend(value),
            _ => {}
        }
        for (target, args) in block
            .terminator
            .successors()
            .into_iter()
            .zip(super::edge_arguments(&block.terminator))
        {
            let params = func
                .blocks
                .get(target.0 as usize)
                .map_or(&[][..], |block| block.params.as_slice());
            for (&param, &arg) in params.iter().zip(args) {
                incoming.entry(param).or_default().push(arg);
            }
            uses.extend(args.iter().skip(params.len()).copied());
        }
    }
    incoming
}

#[derive(Hash, PartialEq, Eq)]
struct Slot<'a> {
    member: Member<'a>,
    ty: &'a HirType,
}

impl<'a> From<&'a Field> for Slot<'a> {
    fn from(field: &'a Field) -> Self {
        Self {
            member: Member::from(field),
            ty: &field.ty,
        }
    }
}

/// A member's identity without its type: public names ignore owners, private
/// names retain them ([`Field::names_the_same_member`]).
#[derive(Hash, PartialEq, Eq)]
struct Member<'a> {
    name: &'a PropertyKey,
    declared_by: Option<TypeId>,
}

impl<'a> From<&'a Field> for Member<'a> {
    fn from(field: &'a Field) -> Self {
        Self {
            name: &field.name,
            declared_by: if matches!(field.name, PropertyKey::Private(_)) {
                field.declared_by
            } else {
                None
            },
        }
    }
}

/// Whether every object read as a layout's type holds this member. An
/// optional one is erased or possibly-undefined storage, which an object
/// without it answers as `undefined`, so it decides nothing about what the
/// object is.
pub(super) fn requires(field: &Field) -> bool {
    !matches!(
        field.ty,
        HirType::Erased | HirType::PossiblyUndefined(_) | HirType::Void
    )
}

struct Graph<'a> {
    program: &'a Program,
    layout_of: FxHashMap<TypeId, usize>,
    edges: Vec<Vec<usize>>,
    all_layouts: Option<usize>,
    erased: Option<usize>,
    /// What every promise reaches: the slots of the program's reactions.
    reactions: Option<usize>,
}

impl<'a> Graph<'a> {
    fn build(program: &'a Program) -> Self {
        let count = program.layouts.len();
        let mut graph = Self {
            program,
            layout_of: FxHashMap::default(),
            edges: vec![Vec::new(); 2 * count],
            all_layouts: None,
            erased: None,
            reactions: None,
        };
        for (at, layout) in program.layouts.iter().enumerate() {
            for ty in &layout.types {
                graph.layout_of.entry(*ty).or_insert(at);
            }
            // Real layout nodes are [0, count); their slot nodes follow them.
            graph.edges[count + at].push(at);
        }
        for (at, layout) in program.layouts.iter().enumerate() {
            for above in layout.base.iter().chain(&layout.interfaces) {
                if let Some(&above) = graph.layout_of.get(above) {
                    graph.edges[count + above].push(count + at);
                }
            }
            for field in &layout.fields {
                graph.reference(at, &field.ty);
            }
        }
        let casts = program.slot_sources();
        let boundary = (!casts.opaque_erasure && !casts.boundary.is_empty()).then(|| {
            let boundary = graph.node();
            for &ty in &casts.boundary {
                graph.reference(boundary, ty);
            }
            boundary
        });
        if let Some(erased) = graph.erased {
            // The sources are explicit erasures, runtime array projections
            // and promise settlement, or opaque native/ABI inputs. Array and
            // map value reads, field reads (including dynamic layout reads),
            // calls to compiled bodies, exception handoffs and control-flow
            // joins reuse existing tags. Unchecked JSON.parse, Reflect's
            // dynamic member access and structuredClone have no such
            // lowering. A typed JSON.parse creates ordinary typed values;
            // compiling the TS JSON implementation uses ordinary HIR too.
            // N-API unknown inputs and WinRT unboxing cannot introduce a
            // reference to a compiled layout. See `ErasedSources` for the
            // runtime cases and the fallback for an open native surface.
            for &ty in &casts.erased_types {
                graph.reference(erased, ty);
            }
        }
        for &(target, source) in &casts.pairs {
            graph.edges[count + target].push(count + source);
        }
        if let Some(reactions) = graph.reactions {
            for &state in &casts.reactions {
                let slot = match state {
                    Some(at) => count + at,
                    None => graph.any_layout(),
                };
                graph.edges[reactions].push(slot);
            }
        }
        graph.structural_prefixes();
        let known = if casts.unerased.is_empty() {
            Vec::new()
        } else if casts.opaque_erasure || casts.erased.contains(&None) {
            (0..count).collect()
        } else {
            graph.known_erasable_layouts(&casts.erased)
        };
        graph.unerasures(&casts.unerased, &known);
        let exposed = boundary.is_some_and(|boundary| graph.exposes_erased(boundary));
        if exposed && !casts.unerased.is_empty() && known.len() != count {
            let remaining: Vec<_> = (0..count)
                .filter(|at| known.binary_search(at).is_err())
                .collect();
            graph.unerasures(&casts.unerased, &remaining);
        }
        let opaque = casts.opaque_erasure || exposed;
        if opaque && let Some(erased) = graph.erased {
            let any = graph.any_layout();
            graph.edges[erased].push(any);
        }
        #[cfg(test)]
        super::cycles_oracle::record_work(
            graph.edges.len() + graph.edges.iter().map(Vec::len).sum::<usize>(),
        );
        graph
    }

    /// The ABI can read and write the layouts of the objects it actually
    /// gets, including e.g. a derived object's fields through a base-typed
    /// return or an unchecked unerase. Follow the slot and field edges after
    /// adding every unerase of a known erasure. This is a fixed point: if the
    /// walk cannot reach an erased slot, the ABI introduces no additional
    /// sources. If it can, all layouts become sources, including every layout
    /// any new unerase edge could expose. A further exposure walk could only
    /// find more erased slots with that same answer.
    fn exposes_erased(&self, boundary: usize) -> bool {
        let Some(erased) = self.erased else {
            return false;
        };
        let mut seen = vec![false; self.edges.len()];
        let mut pending = vec![boundary];
        seen[boundary] = true;
        while let Some(at) = pending.pop() {
            if at == erased {
                return true;
            }
            for &next in &self.edges[at] {
                if !std::mem::replace(&mut seen[next], true) {
                    pending.push(next);
                }
            }
        }
        false
    }

    fn node(&mut self) -> usize {
        let at = self.edges.len();
        self.edges.push(Vec::new());
        at
    }

    fn any_layout(&mut self) -> usize {
        if let Some(at) = self.all_layouts {
            return at;
        }
        let at = self.node();
        let count = self.program.layouts.len();
        self.edges[at].extend(count..2 * count);
        self.all_layouts = Some(at);
        at
    }

    /// The program's reactions, as one node every promise reaches; its edges
    /// are added once the subscriptions are read.
    fn reactions(&mut self) -> usize {
        if let Some(at) = self.reactions {
            return at;
        }
        let at = self.node();
        self.reactions = Some(at);
        at
    }

    /// The old `reaches` relation, with shared unknown targets and a first-wins
    /// type index. Exhaustive so a new HIR type must decide its reference edges.
    fn reference(&mut self, from: usize, ty: &HirType) {
        let target = match ty {
            HirType::PossiblyUndefined(payload) => {
                self.reference(from, payload);
                return;
            }
            HirType::Managed(ManagedType::Object(id)) => match self.layout_of.get(id).copied() {
                Some(at) => self.program.layouts.len() + at,
                None => self.any_layout(),
            },
            // A promise holds its payload and its reactions' state.
            HirType::Managed(ManagedType::Promise(payload)) => {
                self.reference(from, payload);
                self.reactions()
            }
            HirType::Managed(
                ManagedType::Array(element)
                | ManagedType::View(element)
                | ManagedType::Set(element),
            ) => {
                self.reference(from, element);
                return;
            }
            HirType::Managed(ManagedType::Map(key, value) | ManagedType::Table(key, value)) => {
                self.reference(from, key);
                self.reference(from, value);
                return;
            }
            HirType::Erased => {
                if let Some(at) = self.erased {
                    at
                } else {
                    let at = self.node();
                    self.erased = Some(at);
                    at
                }
            }
            HirType::Managed(ManagedType::Identity) => self.any_layout(),
            HirType::NativePointer(_)
                if ty
                    .counted_family()
                    .is_some_and(native::Family::holds_closures) =>
            {
                self.any_layout()
            }
            HirType::Managed(
                ManagedType::String
                | ManagedType::BoxedBigInt
                | ManagedType::Template
                | ManagedType::Date
                | ManagedType::RegExp
                | ManagedType::Region
                | ManagedType::Buffer
                | ManagedType::AnyView
                | ManagedType::DataView
                | ManagedType::Symbol,
            )
            | HirType::NativePointer(_)
            | HirType::Void
            | HirType::Never
            | HirType::Bool
            | HirType::Int { .. }
            | HirType::Float { .. }
            | HirType::BigInt => return,
        };
        self.edges[from].push(target);
    }

    fn structural_prefixes(&mut self) {
        let program = self.program;
        let count = program.layouts.len();
        let root = self.node();
        // A trie edge is exactly lower::same_slot: public names ignore owners,
        // private names retain them, and HIR types compare in full.
        let mut prefixes: FxHashMap<(usize, Slot<'_>), usize> = FxHashMap::default();
        let mut terminal = Vec::with_capacity(count);
        for (source, layout) in program.layouts.iter().enumerate() {
            let mut prefix = root;
            for field in &layout.fields {
                let key = (prefix, Slot::from(field));
                prefix = if let Some(&next) = prefixes.get(&key) {
                    next
                } else {
                    let next = self.node();
                    self.edges[prefix].push(next);
                    prefixes.insert(key, next);
                    next
                };
            }
            // A prefix reaches the slots with exactly its fields, and by its
            // child edges all longer matching layouts. It shares that suffix
            // walk among every target instead of enumerating their pairs.
            self.edges[prefix].push(count + source);
            terminal.push(prefix);
        }
        let signatures: FxHashSet<TypeId> = program
            .layouts
            .iter()
            .filter(|layout| layout.types.iter().copied().any(is_closure_type))
            .filter_map(|layout| layout.base)
            .collect();
        // Callables are typed by signature as records are by prefix, and an
        // assignable store leaves no operation behind for either: an arrow
        // `(scale = 1) => this.v` stored into a `() => number` field has
        // neither a cast nor a base relation, since a closure's base is only
        // a signature exactly its own. An `as` between comparable function
        // types and the uniform erased entry let any closure reach any
        // callable slot, so every callable slot reaches every callable
        // through one shared node, which keeps the edges linear.
        let mut callables = None;
        for (target, layout) in program.layouts.iter().enumerate() {
            // A record can have the same fields, including none, and still
            // cannot supply the call entry, so a callable slot gets no prefix
            // edges. The plain record view keeps them, so `{}` can still hold
            // a closure.
            if layout.types.iter().any(|&ty| {
                is_closure_type(ty)
                    || program.signature_faces.contains_key(&ty)
                    || signatures.contains(&ty)
            }) {
                let shared = *callables.get_or_insert_with(|| self.node());
                self.edges[count + target].push(shared);
                self.edges[shared].push(count + target);
                continue;
            }
            // This includes a reflexive relationship. The old search already
            // started at the target itself, so reachability is unchanged.
            self.edges[count + target].push(terminal[target]);
        }
    }

    /// **Held by an erased value** is the slot closure of the types the program
    /// erases: a `Base` erased can be any layout a `Base` slot holds, so its
    /// subclasses, prefix layouts and cast sources too. Only slot and prefix
    /// nodes are followed, never a layout's reference fields: those lead to
    /// what an object *points at*, not to what it *is*. An erased type with no
    /// layout here could be anything. The edges [`Self::unerasures`] adds from
    /// these go from an unerased type's slot to layouts already in that
    /// closure, so the closure they would give, computed again, is the same:
    /// an unerased value erased again is one of the objects that were erased.
    fn known_erasable_layouts(&self, erased: &[Option<usize>]) -> Vec<usize> {
        if erased.is_empty() {
            return Vec::new();
        }
        let count = self.program.layouts.len();
        let mut seen = vec![false; self.edges.len()];
        let mut work: Vec<usize> = erased.iter().flatten().map(|at| count + at).collect();
        for &at in &work {
            seen[at] = true;
        }
        while let Some(at) = work.pop() {
            for &next in &self.edges[at] {
                if next >= count && !std::mem::replace(&mut seen[next], true) {
                    work.push(next);
                }
            }
        }
        (0..count).filter(|&at| seen[count + at]).collect()
    }

    /// What an `Unerase` to each type the program unerases to can produce,
    /// given the possible layouts of an erased object.
    ///
    /// **Read as the type** is supplying every member it requires: as a field
    /// with the same member identity, or as an owner of the type's interface
    /// family for that member. Every backend reads a value through its type's
    /// members -- positionally or through its family row -- so an object
    /// lacking one is not a value of that type at all; the JVM checkcasts it.
    /// An `instanceof Leaf` licensing an unerase to `Leaf` therefore cannot
    /// produce the cyclic `Link` erased beside it, which holds no `n`, and a
    /// `Leaf[]` stays acyclic. A `Knot { next; w }` narrowed to `Weighted { w }`
    /// by a type guard is held there, though `w` is not its first field.
    /// An assignment from `any` can unerase to a function slot without a tag
    /// check. It can then store a non-callable, so the erasure sources still
    /// supply those edges even though record prefixes cannot supply them.
    fn unerasures(&mut self, targets: &[Option<usize>], erasable: &[usize]) {
        let program = self.program;
        let count = program.layouts.len();
        if erasable.is_empty() || !targets.iter().any(Option::is_some) {
            return;
        }
        // Who supplies each member, ascending by layout so a membership test
        // is a binary search: as a field, by member identity, and as an owner
        // of a face's family, by face layout and member name.
        let mut by_field: FxHashMap<Member<'_>, Vec<usize>> = FxHashMap::default();
        for (at, layout) in program.layouts.iter().enumerate() {
            for field in &layout.fields {
                let suppliers = by_field.entry(Member::from(field)).or_default();
                if suppliers.last() != Some(&at) {
                    suppliers.push(at);
                }
            }
        }
        let mut by_family: FxHashMap<(usize, &PropertyKey), Vec<usize>> = FxHashMap::default();
        for family in &program.interface_access.families {
            let Some(&face) = self.layout_of.get(&family.face) else {
                continue;
            };
            by_family.entry((face, &family.member)).or_default().extend(
                family
                    .owners
                    .iter()
                    .filter_map(|owner| self.layout_of.get(owner)),
            );
        }
        for owners in by_family.values_mut() {
            owners.sort_unstable();
            owners.dedup();
        }
        let none: &[usize] = &[];
        for &target in targets.iter().flatten() {
            let mut candidates: Vec<usize> = erasable
                .iter()
                .copied()
                .filter(|&at| at != target)
                .collect();
            for field in program.layouts[target]
                .fields
                .iter()
                .filter(|f| requires(f))
            {
                if candidates.is_empty() {
                    break;
                }
                let fields = by_field
                    .get(&Member::from(field))
                    .map_or(none, Vec::as_slice);
                let families = by_family
                    .get(&(target, &field.name))
                    .map_or(none, Vec::as_slice);
                candidates.retain(|at| {
                    fields.binary_search(at).is_ok() || families.binary_search(at).is_ok()
                });
            }
            self.edges[count + target].extend(candidates.into_iter().map(|at| count + at));
        }
    }

    /// Every node from which a layout holding a foreign handle is reachable.
    fn foreign(self) -> ForeignReleases {
        let count = self.program.layouts.len();
        let mut backwards = vec![Vec::new(); self.edges.len()];
        for (from, edges) in self.edges.iter().enumerate() {
            for &to in edges {
                backwards[to].push(from);
            }
        }
        let mut reaches = vec![false; self.edges.len()];
        let mut work: Vec<usize> = (0..count)
            .filter(|&at| {
                self.program.layouts[at]
                    .fields
                    .iter()
                    .any(|field| holds_foreign(&field.ty))
            })
            .collect();
        let any = !work.is_empty();
        for &at in &work {
            reaches[at] = true;
        }
        while let Some(at) = work.pop() {
            for &from in &backwards[at] {
                if !std::mem::replace(&mut reaches[from], true) {
                    work.push(from);
                }
            }
        }
        ForeignReleases {
            layout_of: self.layout_of,
            slot: reaches[count..2 * count].to_vec(),
            any,
        }
    }

    /// Every node from which a layout whose release is not proved inert is
    /// reachable ([`InertReleases`]): the layouts holding a field of a type
    /// that is not inert before any edge to another layout is followed, and
    /// the erased value and promise reactions, which can be anything.
    fn inert(self) -> InertReleases {
        let count = self.program.layouts.len();
        let mut backwards = vec![Vec::new(); self.edges.len()];
        for (from, edges) in self.edges.iter().enumerate() {
            for &to in edges {
                backwards[to].push(from);
            }
        }
        let mut live = vec![false; self.edges.len()];
        let mut work: Vec<usize> = (0..count)
            .filter(|&at| {
                self.program.layouts[at]
                    .fields
                    .iter()
                    .any(|field| !inert_before_layouts(&field.ty))
            })
            .chain(self.erased)
            .chain(self.reactions)
            .collect();
        for &at in &work {
            live[at] = true;
        }
        while let Some(at) = work.pop() {
            for &from in &backwards[at] {
                if !std::mem::replace(&mut live[from], true) {
                    work.push(from);
                }
            }
        }
        InertReleases {
            layout_of: self.layout_of,
            slot: live[count..2 * count].iter().map(|live| !live).collect(),
        }
    }

    fn answer(self) -> Cycles {
        let count = self.program.layouts.len();
        let component = strongly_connected(&self.edges);
        let mut members = vec![0usize; self.edges.len()];
        for &of in &component {
            members[of] += 1;
        }
        // Slot/prefix cycles alone are assignability, not object cycles. Only
        // real layouts are answered, and only reference fields leave them.
        // A path from a real layout back to itself contains a reference edge,
        // exactly as the old graph of fully expanded field edges did.
        let cyclic: Vec<bool> = (0..count).map(|at| members[component[at]] > 1).collect();
        let mut backwards = vec![Vec::new(); self.edges.len()];
        for (from, edges) in self.edges.iter().enumerate() {
            for &to in edges {
                backwards[to].push(from);
            }
        }
        let mut reaches = vec![false; self.edges.len()];
        let mut work: Vec<usize> = (0..count).filter(|&at| cyclic[at]).collect();
        for &at in &work {
            reaches[at] = true;
        }
        while let Some(at) = work.pop() {
            for &from in &backwards[at] {
                if !std::mem::replace(&mut reaches[from], true) {
                    work.push(from);
                }
            }
        }
        Cycles {
            cyclic,
            layout_of: self.layout_of,
            reaches_a_cycle: reaches[count..2 * count].to_vec(),
        }
    }
}

pub(super) fn analyze(program: &Program) -> Cycles {
    Graph::build(program).answer()
}

pub(super) fn foreign_releases(program: &Program) -> ForeignReleases {
    Graph::build(program).foreign()
}

pub(super) fn inert_releases(program: &Program) -> InertReleases {
    Graph::build(program).inert()
}

/// Which values are **proved release-inert**: giving one up frees memory the
/// program's own runtime made and gives up its parts, and nothing else -- no
/// foreign release, destructor, finalizer, `GType` free function or program
/// code runs, and nothing outside the program can observe when it happens.
///
/// A positive proof, so anything it cannot show is not inert: a primitive
/// is; a string is; an array, set or map is when its elements are; an
/// object is when every layout a slot of its type can hold -- itself, a
/// subclass, a structural match, what an erasure can put back
/// ([`Graph::build`]'s slot edges) -- has only inert fields, transitively,
/// a cycle being inert only when every member is. Everything else is not:
/// an erased value, a promise (its reason has no type, its reactions hold
/// closures), a buffer or view (its memory may be a host's), a date, regular
/// expression, template or region, and every native form -- branded,
/// `@ntsClass` or `@ntsProtocol`, `Boxed`, `Owned`, `GObject`, COM,
/// Objective-C.
///
/// Built once per program from the cycle graph ([`Program::inert_releases`]).
#[derive(Debug, Default)]
pub struct InertReleases {
    /// The first layout naming each object type.
    layout_of: FxHashMap<TypeId, usize>,
    /// By layout index: whether every layout a slot of that layout's type can
    /// hold is inert.
    slot: Vec<bool>,
}

impl InertReleases {
    /// Whether giving up a value of this type is proved to run nothing.
    /// Exhaustive, so a new HIR type must decide what its release does.
    #[must_use]
    pub fn proved(&self, ty: &HirType) -> bool {
        match ty {
            HirType::Managed(ManagedType::Object(id)) => {
                self.layout_of.get(id).is_some_and(|&at| self.slot[at])
            }
            HirType::PossiblyUndefined(payload)
            | HirType::Managed(ManagedType::Array(payload) | ManagedType::Set(payload)) => {
                self.proved(payload)
            }
            HirType::Managed(ManagedType::Map(key, value) | ManagedType::Table(key, value)) => {
                self.proved(key) && self.proved(value)
            }
            HirType::Managed(
                ManagedType::String | ManagedType::BoxedBigInt | ManagedType::Symbol,
            )
            | HirType::Void
            | HirType::Never
            | HirType::Bool
            | HirType::Int { .. }
            | HirType::Float { .. }
            | HirType::BigInt => true,
            HirType::Managed(
                ManagedType::Promise(_)
                | ManagedType::View(_)
                | ManagedType::Template
                | ManagedType::Date
                | ManagedType::RegExp
                | ManagedType::Region
                | ManagedType::Buffer
                | ManagedType::AnyView
                | ManagedType::DataView
                | ManagedType::Identity,
            )
            | HirType::Erased
            | HirType::NativePointer(_) => false,
        }
    }

    /// Globals start with an inert scalar, null pointer or undefined tag.
    /// Every other occupant comes from a placed store. One unproved value
    /// keeps every store: even an inert write may displace that value after
    /// another call, a loop iteration or re-entry.
    pub(super) fn keep_owed_global_stores<'f>(
        &self,
        funcs: impl IntoIterator<Item = &'f Func>,
        kept: &mut FxHashSet<u32>,
    ) {
        for func in funcs {
            let private = std::cell::OnceCell::new();
            for op in func.blocks.iter().flat_map(|block| &block.ops) {
                if let OpKind::GlobalSet { global, value } = func.value(*op).kind
                    && !kept.contains(&global)
                    && !self.proved_value(func, value)
                    && !(fresh_allocation(func, value)
                        && private
                            .get_or_init(|| self.private_allocations(func))
                            .get(&value)
                            == Some(&Some(global)))
                {
                    kept.insert(global);
                }
            }
        }
    }

    fn proved_value(&self, func: &Func, value: ValueId) -> bool {
        let op = func.value(value);
        let payload = match op.kind {
            OpKind::Erase { value, .. } => func.value(value),
            _ => op,
        };
        matches!(payload.kind, OpKind::ConstNull | OpKind::ConstUndefined)
            || self.proved(&payload.ty)
    }

    /// Fresh allocations used only to initialize their own inert fields and
    /// to store into one global. The caller also proves that global unread.
    /// Fresh record fields begin with inert zeroes, and a fresh empty array
    /// has no elements to release. Any other use can expose or mutate their
    /// contents. This fact should join #1045's shared pre-RC `FramePlan`:
    /// placement sees every global write as publication, while this query
    /// allows the one destination whose visibility the caller proves.
    fn private_allocations(&self, func: &Func) -> FxHashMap<ValueId, Option<u32>> {
        let mut private: FxHashMap<_, _> = func
            .blocks
            .iter()
            .flat_map(|block| &block.ops)
            .copied()
            .filter(|&value| fresh_allocation(func, value) && !self.proved_value(func, value))
            .map(|value| (value, None))
            .collect();
        for block in &func.blocks {
            for &at in &block.ops {
                let kind = &func.value(at).kind;
                super::verify::reads(kind).each(|operand| {
                    let Some(destination) = private.get_mut(&operand) else {
                        return;
                    };
                    match *kind {
                        OpKind::FieldSet { object, value, .. }
                            if object == operand
                                && value != operand
                                && matches!(func.value(object).kind, OpKind::ObjectNew { .. })
                                && self.proved_value(func, value) => {}
                        OpKind::GlobalSet { global, .. }
                            if destination.is_none_or(|previous| previous == global) =>
                        {
                            *destination = Some(global);
                        }
                        _ => {
                            private.remove(&operand);
                        }
                    }
                });
            }
            for operand in super::verify::terminator_operands(&block.terminator) {
                private.remove(&operand);
            }
        }
        private
    }
}

fn fresh_allocation(func: &Func, value: ValueId) -> bool {
    let op = func.value(value);
    match (&op.kind, &op.ty) {
        (OpKind::ObjectNew { .. }, HirType::Managed(ManagedType::Object(_))) => true,
        (OpKind::ArrayNew { length, .. }, HirType::Managed(ManagedType::Array(_))) => {
            super::holes::constant_length(func, *length) == Some(0)
        }
        _ => false,
    }
}

/// [`InertReleases::proved`] of a field's type before any edge to another
/// layout is followed: an object is answered by the graph, so it is inert
/// here, and a container is what its parts are.
fn inert_before_layouts(ty: &HirType) -> bool {
    match ty {
        HirType::Managed(ManagedType::Object(_)) => true,
        HirType::PossiblyUndefined(payload)
        | HirType::Managed(ManagedType::Array(payload) | ManagedType::Set(payload)) => {
            inert_before_layouts(payload)
        }
        HirType::Managed(ManagedType::Map(key, value) | ManagedType::Table(key, value)) => {
            inert_before_layouts(key) && inert_before_layouts(value)
        }
        other => InertReleases::default().proved(other),
    }
}

/// Which references, given up, can free a foreign handle and so run program
/// code before the release returns. Built once per program from the cycle
/// graph ([`Program::foreign_releases`]).
#[derive(Debug, Default)]
pub struct ForeignReleases {
    /// The first layout naming each object type.
    layout_of: FxHashMap<TypeId, usize>,
    /// By layout index: whether a slot of that layout's type can lead to a
    /// layout holding a handle or an erased value, itself included.
    slot: Vec<bool>,
    /// Whether any layout holds one: what a type with no layout here, or a
    /// promise's reactions, can lead to.
    any: bool,
}

impl ForeignReleases {
    /// Whether giving up a value of this type can free a foreign handle.
    /// Exhaustive, so a new HIR type must decide what its release gives up.
    #[must_use]
    pub fn release_can_reenter(&self, ty: &HirType) -> bool {
        match ty {
            HirType::PossiblyUndefined(payload) => self.release_can_reenter(payload),
            // An uncounted pointer view can keep a foreign-counted owner
            // alive, and an erased value can be a handle itself.
            HirType::Erased
            | HirType::NativePointer(_)
            | HirType::Managed(ManagedType::Identity) => true,
            HirType::Managed(ManagedType::Object(id)) => {
                self.layout_of.get(id).map_or(self.any, |&at| self.slot[at])
            }
            // A pending promise holds its reactions' states, which can be any
            // layout a subscription names.
            HirType::Managed(ManagedType::Promise(_)) => self.any,
            HirType::Managed(
                ManagedType::Array(element)
                | ManagedType::View(element)
                | ManagedType::Set(element),
            ) => self.release_can_reenter(element),
            HirType::Managed(ManagedType::Map(key, value) | ManagedType::Table(key, value)) => {
                self.release_can_reenter(key) || self.release_can_reenter(value)
            }
            HirType::Managed(
                ManagedType::String
                | ManagedType::BoxedBigInt
                | ManagedType::Template
                | ManagedType::Date
                | ManagedType::RegExp
                | ManagedType::Region
                | ManagedType::Buffer
                | ManagedType::AnyView
                | ManagedType::DataView
                | ManagedType::Symbol,
            )
            | HirType::Void
            | HirType::Never
            | HirType::Bool
            | HirType::Int { .. }
            | HirType::Float { .. }
            | HirType::BigInt => false,
        }
    }
}

/// Whether a field of this type gives up a foreign handle when its object is
/// freed, before following any edge to another layout: a handle or an erased
/// value, held directly or by a container the field owns.
fn holds_foreign(ty: &HirType) -> bool {
    match ty {
        HirType::PossiblyUndefined(payload)
        | HirType::Managed(
            ManagedType::Array(payload)
            | ManagedType::View(payload)
            | ManagedType::Set(payload)
            | ManagedType::Promise(payload),
        ) => holds_foreign(payload),
        HirType::Managed(ManagedType::Map(key, value) | ManagedType::Table(key, value)) => {
            holds_foreign(key) || holds_foreign(value)
        }
        HirType::Erased | HirType::NativePointer(_) | HirType::Managed(ManagedType::Identity) => {
            true
        }
        HirType::Managed(
            ManagedType::Object(_)
            | ManagedType::String
            | ManagedType::BoxedBigInt
            | ManagedType::Template
            | ManagedType::Date
            | ManagedType::RegExp
            | ManagedType::Region
            | ManagedType::Buffer
            | ManagedType::AnyView
            | ManagedType::DataView
            | ManagedType::Symbol,
        )
        | HirType::Void
        | HirType::Never
        | HirType::Bool
        | HirType::Int { .. }
        | HirType::Float { .. }
        | HirType::BigInt => false,
    }
}

#[cfg(test)]
mod tests {
    use super::raised_only;
    use crate::hir::{
        Absent, Block, BlockId, Callee, Func, HirType, Op, OpKind, Terminator, ValueId,
    };
    use nts_diagnostics::{Location, SourceId, Span};
    use nts_semantic_schema::Origin;
    use rustc_hash::FxHashSet;

    fn body(kinds: Vec<OpKind>) -> Func {
        let origin = Origin::source(Location {
            file: SourceId(0),
            span: Span::new(0, 1),
        });
        let ops = (0..kinds.len())
            .map(|at| ValueId(u32::try_from(at).expect("test value")))
            .collect();
        Func {
            name: "f".to_owned(),
            params: Vec::new(),
            return_type: HirType::Void,
            written_return: None,
            written_return_elements: Vec::new(),
            validation: None,
            result_absent: Absent::Impossible,
            values: kinds
                .into_iter()
                .map(|kind| Op {
                    kind,
                    ty: HirType::Void,
                    origin: origin.clone(),
                })
                .collect(),
            blocks: vec![Block {
                params: Vec::new(),
                ops,
                terminator: Terminator::Unreachable,
            }],
            origin,
            exported: false,
            raises: false,
            initializes_receiver: false,
            abstract_declaration: false,
            async_result: None,
            frame: None,
            obligations: Vec::new(),
            exact: rustc_hash::FxHashMap::default(),
        }
    }

    fn erase(value: u32) -> OpKind {
        OpKind::Erase {
            value: ValueId(value),
            absent: Absent::Impossible,
            slots: Absent::Impossible,
        }
    }

    fn external(name: &str, args: &[u32]) -> OpKind {
        OpKind::Call {
            callee: Callee::External(name.to_owned()),
            args: args.iter().copied().map(ValueId).collect(),
            frame: None,
        }
    }

    /// The implementation this replaced, kept as the oracle: it collected
    /// every operand of the body before looking for a raise.
    fn raised_only_by_used_set(func: &Func) -> FxHashSet<ValueId> {
        let mut raised = FxHashSet::default();
        let mut used = FxHashSet::default();
        for op in &func.values {
            match &op.kind {
                OpKind::Call {
                    callee: Callee::External(name),
                    args,
                    ..
                } if name == "nts_uncaught" => {
                    if let Some((value, rest)) = args.split_first() {
                        raised.insert(*value);
                        used.extend(rest.iter().copied());
                    }
                }
                OpKind::Retain(_) | OpKind::Release(_) => {}
                kind => used.extend(crate::hir::operands_of(kind)),
            }
        }
        for block in &func.blocks {
            used.extend(crate::hir::operands_of_terminator(&block.terminator));
        }
        raised.retain(|value| {
            !used.contains(value) && matches!(func.value(*value).kind, OpKind::Erase { .. })
        });
        raised
    }

    fn agrees(func: &Func, expected: &[u32]) {
        let expected: FxHashSet<ValueId> = expected.iter().copied().map(ValueId).collect();
        assert_eq!(raised_only_by_used_set(func), expected, "oracle");
        assert_eq!(raised_only(func), expected);
    }

    #[test]
    fn a_body_that_raises_nothing_has_no_raised_values() {
        agrees(
            &body(vec![OpKind::ConstNull, erase(0), external("nts_log", &[1])]),
            &[],
        );
    }

    #[test]
    fn an_erasure_read_elsewhere_is_struck() {
        agrees(
            &body(vec![
                OpKind::ConstNull,
                erase(0),
                external("nts_uncaught", &[1]),
                external("nts_log", &[1]),
            ]),
            &[],
        );
    }

    #[test]
    fn an_erasure_read_only_by_its_raise_is_kept() {
        // A retain or release is no read; a non-erasure is never kept.
        agrees(
            &body(vec![
                OpKind::ConstNull,
                erase(0),
                external("nts_uncaught", &[1]),
                OpKind::Retain(ValueId(1)),
                external("nts_uncaught", &[0]),
            ]),
            &[1],
        );
    }

    #[test]
    fn two_raises_sharing_a_value_keep_it() {
        agrees(
            &body(vec![
                OpKind::ConstNull,
                erase(0),
                external("nts_uncaught", &[1]),
                external("nts_uncaught", &[1]),
            ]),
            &[1],
        );
    }

    #[test]
    fn a_value_passed_beside_a_raised_one_is_struck() {
        agrees(
            &body(vec![
                OpKind::ConstNull,
                erase(0),
                erase(0),
                external("nts_uncaught", &[1, 2]),
                external("nts_uncaught", &[2]),
            ]),
            &[1],
        );
    }

    #[test]
    fn a_terminal_raise_join_can_test_a_tag_without_exposing_the_payload() {
        let payload = ValueId(4);
        let target = BlockId(1);
        let mut func = body(vec![
            OpKind::ConstNull,
            erase(0),
            external("nts_raise_take", &[]),
            OpKind::TagOf { value: ValueId(2) },
            OpKind::BlockParam(0),
            external("nts_uncaught", &[4]),
        ]);
        func.blocks[0].ops.truncate(4);
        func.blocks[0].terminator = Terminator::Branch {
            cond: ValueId(3),
            then_target: target,
            then_args: vec![ValueId(1)],
            else_target: target,
            else_args: vec![ValueId(2)],
        };
        func.blocks.push(Block {
            params: vec![payload],
            ops: vec![ValueId(5)],
            terminator: Terminator::Unreachable,
        });
        let expected = [ValueId(1), ValueId(2), payload].into_iter().collect();
        assert_eq!(raised_only(&func), expected);

        func.blocks[1].terminator = Terminator::Return(Some(payload));
        assert!(raised_only(&func).is_empty());
    }
}
