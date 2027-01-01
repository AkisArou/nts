//! `Promise.all` and `Promise.race`.
//!
//! Each makes a promise of every element, as `Promise.resolve` does: one that
//! is a promise is itself, and anything else is a promise already settled with
//! it. Then it subscribes to them in order, before it returns.
//!
//! * **Values one array holds** are collected by the runtime
//!   (`nts_promise_all`): one combinator, and an array the promises fill.
//! * **A tuple of values represented differently**, `Promise<[number, string]>`,
//!   is built by the program, which is the only party that knows its layout.
//!   The reactions share one state record. Each job knows its input position,
//!   and the last fulfilment reads the sources at their own types.

use nts_semantic_schema::syntax;

use crate::hir::{SYNTHETIC_JSON_RECORDS, SYNTHETIC_PROMISE_ALL_STATES};

use super::{
    Absent, ArrayFill, AsyncResult, BinOp, Callee, ClosureInfo, ClosureSource, Copy, Diagnostic,
    Facts, Field, Func, FuncBuilder, HirType, Layout, LayoutCollector, Lowered, LoweringSnapshot,
    ManagedType, NodeId, OpKind, Origin, Param, ParamShape, Shared, Terminator, TypeId, ValueId,
    iterable_walks::Walk,
    promise_settlement::{PAIR, reads_as},
    table_methods::walks_pairs,
};

/// Why a tuple gathered inside a generic is refused, for the reason a reaction
/// there is ([`super::promise_reactions`]).
const A_GATHERING_IN_A_GENERIC: &str = "a `Promise.all` of a tuple inside a generic function or class, whose copies \
                                        would each need their own reaction";

/// A gathering's fixed fields, followed by the sources in input order.
const RESULT: u32 = 0;
const OWED: u32 = 1;
const SOURCES: u32 = 2;

/// Assign the state layout and job names for each gathering site.
pub(super) fn gatherings(probe: &FuncBuilder, closures: &mut Vec<ClosureInfo>) {
    for at in 0..probe.snapshot.nodes.len() {
        let site = NodeId(u32::try_from(at).unwrap_or(u32::MAX));
        if probe.gathered_tuple(site).is_none() {
            continue;
        }
        let generic = std::iter::successors(probe.node(site).parent, |at| probe.node(*at).parent)
            .any(|enclosing| {
                probe
                    .children(enclosing)
                    .into_iter()
                    .any(|child| probe.kind_of(child) == Some(syntax::TYPE_PARAMETER))
            });
        closures.push(ClosureInfo {
            source: ClosureSource::Gathering,
            refusal: generic.then_some(A_GATHERING_IN_A_GENERIC),
            ..ClosureInfo::as_written(site)
        });
    }
}

fn promise_of(payload: HirType) -> HirType {
    HirType::Managed(ManagedType::Promise(Box::new(payload)))
}

fn array_of(element: HirType) -> HirType {
    HirType::Managed(ManagedType::Array(Box::new(element)))
}

/// The shared state and the typed payload readers for one tuple call site.
struct Gathering {
    index: usize,
    tuple: TypeId,
    slots: Vec<Field>,
    payloads: Vec<HirType>,
}

impl Gathering {
    fn tuple_type(&self) -> HirType {
        HirType::Managed(ManagedType::Object(self.tuple))
    }

    fn result_type(&self) -> HirType {
        promise_of(self.tuple_type())
    }

    fn state_type(&self) -> HirType {
        HirType::Managed(ManagedType::Object(self.state_id()))
    }

    fn state_id(&self) -> TypeId {
        let id = SYNTHETIC_PROMISE_ALL_STATES + u32::try_from(self.index).unwrap_or(0);
        debug_assert!(id < SYNTHETIC_JSON_RECORDS, "too many tuple reaction sites");
        TypeId(id)
    }

    fn name(&self) -> String {
        format!("PromiseAll{}", self.index)
    }

    fn reaction(&self, position: u32) -> String {
        format!("{}#element{position}", self.name())
    }

    fn finish(&self) -> String {
        format!("{}#fulfil", self.name())
    }

    fn layout(&self) -> Layout {
        let fields = [
            ("result".to_owned(), self.result_type(), true),
            ("owed".to_owned(), PAIR, false),
        ]
        .into_iter()
        .chain(self.payloads.iter().enumerate().map(|(position, payload)| {
            (
                format!("source{position}"),
                promise_of(payload.clone()),
                true,
            )
        }))
        .map(|(name, ty, readonly)| Field {
            name: name.into(),
            ty,
            readonly,
            declared_by: None,
            written: None,
        })
        .collect();
        Layout {
            types: vec![self.state_id()],
            name: self.name(),
            interfaces: Vec::new(),
            fields,
            methods: std::collections::BTreeMap::new(),
            base: None,
        }
    }
}

/// Lower only the jobs whose state was actually constructed by a call site.
pub(super) fn lower_gathering_jobs(
    layout_collector: &mut LayoutCollector,
    snapshot: &LoweringSnapshot<'_>,
    foreign: &crate::hir::runtime::ForeignTable,
    shared: &Shared,
    lowered: &mut Lowered,
    wanted: &mut std::collections::BTreeSet<usize>,
    index: usize,
) {
    let site = shared.closures[index].node;
    let mut finish = shared.builder(snapshot, foreign, Copy::default());
    let built = finish.gathering_plan(site, index).and_then(|plan| {
        let body = finish.lower_gathering_finish(site, &plan)?;
        for (position, payload) in (0u32..).zip(&plan.payloads) {
            let mut reaction = shared.builder(snapshot, foreign, Copy::default());
            lowered
                .program
                .funcs
                .push(reaction.lower_gathering_reaction(site, &plan, position, payload));
        }
        Ok(body)
    });
    match built {
        Ok(func) => lowered.program.funcs.push(func),
        Err(diagnostic) => lowered.diagnostics.push(diagnostic),
    }
    finish.harvest(wanted, &mut lowered.arrivals);
    layout_collector.collect(&mut lowered.program, finish.layouts.into_layouts());
}

/// A combinator's elements: each one, where the program says how many there
/// are, or the array that holds them.
enum Elements {
    Each(Vec<ValueId>),
    Array(ValueId, HirType),
}

impl FuncBuilder<'_> {
    /// The tuple `site` gathers, where it is a `Promise.all` whose result is
    /// one that no array holds.
    fn gathered_tuple(&self, site: NodeId) -> Option<TypeId> {
        if self.kind_of(site) != Some(syntax::CALL_EXPRESSION) {
            return None;
        }
        let callee = self.call_site(site)?.callee;
        let (global, member) = self.builtin_global_member(callee)?;
        if global.name != "Promise" || member != "all" {
            return None;
        }
        let Some(HirType::Managed(ManagedType::Promise(payload))) = self.type_of(site) else {
            return None;
        };
        match *payload {
            HirType::Managed(ManagedType::Object(tuple)) => Some(tuple),
            _ => None,
        }
    }

    /// `Promise.all(xs)`, which is `collecting`, and `Promise.race(xs)`.
    ///
    /// One function because they are one machine with two dials: both subscribe
    /// to every element in order before returning, and both settle their result
    /// once. What differs is whether the values are kept.
    pub(super) fn combinator(
        &mut self,
        id: NodeId,
        arguments: &[NodeId],
        collecting: bool,
    ) -> Result<ValueId, Diagnostic> {
        let [only] = arguments else {
            // `Promise.all()` and `Promise.all(a, b)` are both type errors, so
            // arriving here means the shape is not what this reads.
            return Err(self.unsupported(id, "a `Promise` combinator with these arguments"));
        };
        if self.gathered_tuple(id).is_some() {
            return self.gather(id, *only);
        }
        // Asked of the promises, before the result's type: a promise of a C
        // handle settles outside the value `all` collects
        // (`NtsPromise::native`), and the runtime's collector reads values. Not
        // left to `Array<NativePointer>` being unrepresentable: the day it
        // represents, this still refuses.
        if collecting && self.gathers_handles(*only) {
            return Err(self.unsupported(id, "`Promise.all` over promises of C handles, which settle outside the value it collects"));
        }
        let ty = self
            .type_of(id)
            .ok_or_else(|| self.unrepresentable(id, "a `Promise` combinator result"))?;
        let HirType::Managed(ManagedType::Promise(payload)) = ty.clone() else {
            return Err(self.unrepresentable(id, "a `Promise` combinator result"));
        };
        let origin = self.origin(id);
        if !collecting {
            let promises = self.promises_of(id, *only, &payload)?;
            return Ok(self.runtime_call("nts_promise_race", vec![promises], ty, origin));
        }
        let HirType::Managed(ManagedType::Array(settles)) = &*payload else {
            return Err(self.unrepresentable(id, "a `Promise.all` result"));
        };
        let promises = self.promises_of(id, *only, settles)?;
        // The result array is allocated here rather than in the runtime:
        // whether a payload is a double or a pointer is a fact about the type,
        // and an array carries its own descriptor.
        let length = self.push(OpKind::Length(promises), HirType::NUMBER, origin.clone());
        let values = self.push(
            OpKind::ArrayNew {
                length,
                // Filled: the runtime fills it as the promises settle, and the program receives it only once every one has; a rejection delivers the reason instead.
                fill: ArrayFill::Filled,
                region: None,
            },
            array_of((**settles).clone()),
            origin.clone(),
        );
        Ok(self.runtime_call("nts_promise_all", vec![promises, values], ty, origin))
    }

    /// Whether an element of `argument` is a promise of a C handle.
    fn gathers_handles(&mut self, argument: NodeId) -> bool {
        let elements = match self.written_elements(argument) {
            Some(written) => written.iter().map(|&at| self.type_of(at)).collect(),
            None => match self.type_of(argument) {
                Some(HirType::Managed(ManagedType::Array(element))) => vec![Some(*element)],
                Some(HirType::Managed(ManagedType::Object(tuple))) => self
                    .layout_of(argument, tuple)
                    .map(|layout| layout.fields.into_iter().map(|it| Some(it.ty)).collect())
                    .unwrap_or_default(),
                _ => Vec::new(),
            },
        };
        elements.iter().any(|element| {
            matches!(element, Some(HirType::Managed(ManagedType::Promise(held)))
                if matches!(**held, HirType::NativePointer(_)))
        })
    }

    /// An array of a promise of each element of `argument`, every one of which
    /// settles with `settles`: the argument itself where it is one.
    fn promises_of(
        &mut self,
        id: NodeId,
        argument: NodeId,
        settles: &HirType,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(id);
        let element = promise_of(settles.clone());
        match self.combined_elements(id, argument)? {
            Elements::Array(array, held) if held == element => Ok(array),
            Elements::Array(array, held) => {
                let length = self.push(OpKind::Length(array), HirType::NUMBER, origin.clone());
                let promises = self.promise_array(length, element, &origin);
                self.each_index(length, &origin, |lower, index| {
                    let value = lower.push(
                        OpKind::ArrayGet {
                            array,
                            index,
                            checked: true,
                        },
                        held,
                        origin.clone(),
                    );
                    let promise = lower.as_a_promise(argument, value, settles)?;
                    lower.array_put(promises, index, promise, &origin);
                    Ok(())
                })?;
                Ok(promises)
            }
            Elements::Each(values) => {
                let mut each = Vec::with_capacity(values.len());
                for value in values {
                    each.push(self.as_a_promise(argument, value, settles)?);
                }
                Ok(self.array_of_promises(each, element, &origin))
            }
        }
    }

    /// The elements of a combinator's argument, read in order.
    fn combined_elements(&mut self, id: NodeId, argument: NodeId) -> Result<Elements, Diagnostic> {
        if let Some(written) = self.written_elements(argument) {
            let mut values = Vec::with_capacity(written.len());
            for element in written {
                values.push(self.lower_expression(element)?);
            }
            return Ok(Elements::Each(values));
        }
        let (source, iterator) = self.sequence_source(argument);
        let held = self.lower_expression(source)?;
        match self.values[held.0 as usize].ty.clone() {
            HirType::Managed(ManagedType::Array(element)) if iterator.is_none() => {
                Ok(Elements::Array(held, *element))
            }
            HirType::Managed(ManagedType::Object(tuple)) => {
                let layout = self.layout_of(argument, tuple)?;
                if !crate::hir::is_tuple_layout_name(&layout.name) {
                    return Err(self.unsupported(id, "a `Promise` combinator over a non-array"));
                }
                let origin = self.origin(argument);
                Ok(Elements::Each(
                    (0u32..)
                        .zip(&layout.fields)
                        .map(|(field, held_as)| {
                            self.push(
                                OpKind::FieldGet {
                                    object: held,
                                    field,
                                },
                                held_as.ty.clone(),
                                origin.clone(),
                            )
                        })
                        .collect(),
                ))
            }
            _ => self.walked_elements(id, source, held, iterator),
        }
    }

    /// Read builtin iterable elements in order before subscribing. An
    /// authored iterator can run code while advancing, which needs the
    /// combinator's rejected-promise path as well as a walk.
    fn walked_elements(
        &mut self,
        id: NodeId,
        sequence: NodeId,
        held: ValueId,
        forced: Option<&'static str>,
    ) -> Result<Elements, Diagnostic> {
        let (walk, element) = match self.collection_walk(sequence, held, forced) {
            Ok(walk @ (Walk::Counted { .. } | Walk::Table { .. } | Walk::Text))
                if !walks_pairs(&walk) =>
            {
                let element = match &walk {
                    Walk::Counted { element, .. } | Walk::Table { element, .. } => element.clone(),
                    _ => HirType::Managed(ManagedType::String),
                };
                (walk, element)
            }
            _ => {
                return Err(self.unsupported(
                    id,
                    "a `Promise` combinator whose iterator can throw or yields pairs",
                ));
            }
        };
        if matches!(&element, HirType::Managed(ManagedType::Promise(payload))
            if matches!(**payload, HirType::NativePointer(_)))
        {
            return Err(self.unsupported(
                id,
                "a `Promise` combinator over an iterable of native promises",
            ));
        }
        let array = array_of(element.clone());
        let array = self.collect_a_walk(id, sequence, held, walk, &array)?;
        Ok(Elements::Array(array, element))
    }

    /// The elements of an array literal with no spread and no hole.
    fn written_elements(&self, argument: NodeId) -> Option<Vec<NodeId>> {
        let literal = self.through_assertions(argument);
        if self.kind_of(literal) != Some(syntax::ARRAY_LITERAL_EXPRESSION) {
            return None;
        }
        let elements = self.children(literal);
        elements
            .iter()
            .all(|&element| {
                !matches!(
                    self.kind_of(element),
                    Some(syntax::SPREAD_ELEMENT | syntax::OMITTED_EXPRESSION)
                )
            })
            .then_some(elements)
    }

    /// `Promise.resolve(value)`, settling with `settles`: a promise is itself.
    pub(super) fn as_a_promise(
        &mut self,
        id: NodeId,
        value: ValueId,
        settles: &HirType,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(id);
        let wanted = promise_of(settles.clone());
        match self.values[value.0 as usize].ty.clone() {
            HirType::Managed(ManagedType::Promise(held)) => {
                if *held == *settles {
                    return Ok(value);
                }
                if !reads_as(&held, settles) {
                    return Err(self.unsupported(
                        id,
                        "a `Promise` combinator over a promise whose payload is represented differently",
                    ));
                }
                Ok(self.promise_read_as(value, wanted, &origin))
            }
            // Only the value says whether it is a promise.
            HirType::Erased => {
                let is_promise =
                    self.runtime_call("nts_is_promise", vec![value], HirType::Bool, origin.clone());
                let (itself, made, join) = (self.new_block(), self.new_block(), self.new_block());
                let promise = self.push_block_param(join, wanted.clone(), origin.clone());
                self.terminate(Terminator::Branch {
                    cond: is_promise,
                    then_target: itself,
                    then_args: Vec::new(),
                    else_target: made,
                    else_args: Vec::new(),
                });
                self.switch_to(itself);
                let held = self.push(OpKind::unerase(value), wanted, origin);
                self.terminate(Terminator::Jump {
                    target: join,
                    args: vec![held],
                });
                self.switch_to(made);
                let settled = self.settled_around(id, value, settles.clone())?;
                self.terminate(Terminator::Jump {
                    target: join,
                    args: vec![settled],
                });
                self.switch_to(join);
                Ok(promise)
            }
            _ => self.settled_around(id, value, settles.clone()),
        }
    }

    /// The same promise, held as one of another payload.
    fn promise_read_as(&mut self, promise: ValueId, ty: HirType, origin: &Origin) -> ValueId {
        // A promise is never absent.
        let erased = self.erased(promise, Absent::Impossible, origin);
        self.push(OpKind::unerase(erased), ty, origin.clone())
    }

    fn promise_array(&mut self, length: ValueId, element: HirType, origin: &Origin) -> ValueId {
        self.push(
            OpKind::ArrayNew {
                length,
                // Filled: each promise is stored in order before anything reads one.
                fill: ArrayFill::Filled,
                region: None,
            },
            array_of(element),
            origin.clone(),
        )
    }

    fn array_of_promises(
        &mut self,
        promises: Vec<ValueId>,
        element: HirType,
        origin: &Origin,
    ) -> ValueId {
        #[allow(clippy::cast_precision_loss)]
        let count = promises.len() as f64;
        let length = self.push(OpKind::ConstFloat(count), HirType::NUMBER, origin.clone());
        let array = self.promise_array(length, element, origin);
        for (at, promise) in promises.into_iter().enumerate() {
            #[allow(clippy::cast_precision_loss)]
            let at = at as f64;
            let index = self.push(OpKind::ConstFloat(at), HirType::NUMBER, origin.clone());
            self.array_put(array, index, promise, origin);
        }
        array
    }

    fn array_put(&mut self, array: ValueId, index: ValueId, value: ValueId, origin: &Origin) {
        self.push(
            OpKind::ArraySet {
                array,
                index,
                value,
                checked: true,
            },
            HirType::Void,
            origin.clone(),
        );
    }

    /// What each promise a gathering reads settles with: the payload of an
    /// element that is one, and the tuple's own slot for any other.
    ///
    /// Read from the checker's types, so that the site, which subscribes, and
    /// the closure's body, which reads, agree.
    fn gathered_payloads(
        &mut self,
        site: NodeId,
        slots: &[Field],
    ) -> Result<Vec<HirType>, Diagnostic> {
        let arguments = self.arguments_of(site);
        let [argument] = arguments.as_slice() else {
            return Err(self.unsupported(site, "a `Promise` combinator with these arguments"));
        };
        let held: Vec<Option<HirType>> = if let Some(written) = self.written_elements(*argument) {
            written.iter().map(|&at| self.type_of(at)).collect()
        } else {
            match self.type_of(*argument) {
                Some(HirType::Managed(ManagedType::Object(tuple))) => self
                    .layout_of(*argument, tuple)?
                    .fields
                    .iter()
                    .map(|field| Some(field.ty.clone()))
                    .collect(),
                Some(HirType::Managed(ManagedType::Array(element))) => {
                    vec![Some(*element); slots.len()]
                }
                _ => Vec::new(),
            }
        };
        if held.len() != slots.len() {
            return Err(self.unsupported(
                site,
                "a `Promise.all` of a tuple over other than that many elements",
            ));
        }
        held.into_iter()
            .zip(slots)
            .map(|(held, slot)| match held {
                Some(HirType::Managed(ManagedType::Promise(payload)))
                    if *payload != HirType::Never =>
                {
                    if matches!(*payload, HirType::NativePointer(_)) {
                        return Err(self.unsupported(
                            site,
                            "`Promise.all` over promises of C handles, which settle outside the value it collects",
                        ));
                    }
                    Ok(*payload)
                }
                _ => Ok(slot.ty.clone()),
            })
            .collect()
    }

    /// The elements a `Promise.all` of a tuple of `count` collects.
    fn gathered_values(
        &mut self,
        id: NodeId,
        argument: NodeId,
        count: usize,
        origin: &Origin,
    ) -> Result<Vec<ValueId>, Diagnostic> {
        Ok(match self.combined_elements(id, argument)? {
            Elements::Each(values) => values,
            Elements::Array(array, element) => (0..count)
                .map(|at| {
                    #[allow(clippy::cast_precision_loss)]
                    let at = self.push(
                        OpKind::ConstFloat(at as f64),
                        HirType::NUMBER,
                        origin.clone(),
                    );
                    self.push(
                        OpKind::ArrayGet {
                            array,
                            index: at,
                            checked: true,
                        },
                        element.clone(),
                        origin.clone(),
                    )
                })
                .collect(),
        })
    }

    fn gathering_plan(&mut self, site: NodeId, index: usize) -> Result<Gathering, Diagnostic> {
        let tuple = self
            .gathered_tuple(site)
            .ok_or_else(|| self.unsupported(site, "a `Promise.all` of a tuple that is not one"))?;
        let slots = self.layout_of(site, tuple)?.fields;
        let payloads = self.gathered_payloads(site, &slots)?;
        Ok(Gathering {
            index,
            tuple,
            slots,
            payloads,
        })
    }

    /// `Promise.all` of a tuple: snapshot the sources in operand order, then
    /// register a direct job for each position using the same state record.
    fn gather(&mut self, id: NodeId, argument: NodeId) -> Result<ValueId, Diagnostic> {
        let index = self
            .closures
            .iter()
            .position(|closure| closure.source == ClosureSource::Gathering && closure.node == id)
            .ok_or_else(|| self.unsupported(id, "a `Promise.all` of a tuple with no reaction"))?;
        if let Some(reason) = self.closures[index].refusal {
            return Err(self.unsupported(id, reason));
        }
        let plan = self.gathering_plan(id, index)?;
        let origin = self.origin(id);
        let values = self.gathered_values(id, argument, plan.payloads.len(), &origin)?;
        let sources = values
            .into_iter()
            .zip(&plan.payloads)
            .map(|(value, payload)| self.as_a_promise(argument, value, payload))
            .collect::<Result<Vec<_>, _>>()?;
        let result = self.runtime_call(
            "nts_promise_new",
            Vec::new(),
            plan.result_type(),
            origin.clone(),
        );
        if sources.is_empty() {
            let tuple = self.allocate(plan.tuple_type(), &origin);
            self.fulfil_gathered(id, &plan, result, tuple)?;
            return Ok(result);
        }
        let count = self.push(
            OpKind::ConstInt(sources.len() as i128),
            PAIR,
            origin.clone(),
        );
        self.layouts.push(plan.layout());
        self.used_closures.push(index);
        let state = self.allocate(plan.state_type(), &origin);
        self.field_set(state, RESULT, result, &origin);
        self.field_set(state, OWED, count, &origin);
        for (field, source) in (SOURCES..).zip(sources) {
            self.field_set(state, field, source, &origin);
        }
        for ((position, payload), field) in (0u32..).zip(&plan.payloads).zip(SOURCES..) {
            // Borrow the stored source, so a newly made promise moves into its
            // field. The job receives a separate reference to the shared state.
            let promise = self.gathered_field(state, field, promise_of(payload.clone()), &origin);
            self.push(OpKind::Retain(state), HirType::Void, origin.clone());
            self.push(
                OpKind::Suspend {
                    promise: Some(promise),
                    frame: state,
                    resume: plan.reaction(position),
                    shared: true,
                },
                HirType::Void,
                origin.clone(),
            );
        }
        Ok(result)
    }

    fn gathered_param(&mut self, plan: &Gathering, origin: &Origin) -> (ValueId, Vec<Param>) {
        let ty = plan.state_type();
        let state = self.push(OpKind::Param(0), ty.clone(), origin.clone());
        (
            state,
            vec![Param {
                name: "state".to_owned(),
                shape: ParamShape::Ordinary,
                ty,
                origin: origin.clone(),
                known: Facts::TOP,
                written: None,
            }],
        )
    }

    fn gathered_field(
        &mut self,
        state: ValueId,
        field: u32,
        ty: HirType,
        origin: &Origin,
    ) -> ValueId {
        self.push(
            OpKind::FieldGet {
                object: state,
                field,
            },
            ty,
            origin.clone(),
        )
    }

    /// One element's own job. A rejection settles the result in this job;
    /// the remaining count can reach zero only if every job saw a fulfilment.
    fn lower_gathering_reaction(
        &mut self,
        site: NodeId,
        plan: &Gathering,
        position: u32,
        payload: &HirType,
    ) -> Func {
        let origin = self.origin(site);
        let (state, params) = self.gathered_param(plan, &origin);
        let source = self.gathered_field(
            state,
            SOURCES + position,
            promise_of(payload.clone()),
            &origin,
        );
        let [rejected, fulfilled, last, done] = [(); 4].map(|()| self.new_block());
        let is_rejected = self.runtime_call(
            "nts_promise_is_rejected",
            vec![source],
            HirType::Bool,
            origin.clone(),
        );
        self.terminate(Terminator::Branch {
            cond: is_rejected,
            then_target: rejected,
            then_args: Vec::new(),
            else_target: fulfilled,
            else_args: Vec::new(),
        });
        self.switch_to(rejected);
        let result = self.gathered_field(state, RESULT, plan.result_type(), &origin);
        self.runtime_call(
            "nts_promise_reject_with",
            vec![result, source],
            HirType::Void,
            origin.clone(),
        );
        self.terminate(Terminator::Jump {
            target: done,
            args: Vec::new(),
        });
        self.switch_to(fulfilled);
        let none_owed = self.one_fewer_owed(state, &origin);
        self.terminate(Terminator::Branch {
            cond: none_owed,
            then_target: last,
            then_args: Vec::new(),
            else_target: done,
            else_args: Vec::new(),
        });
        self.switch_to(last);
        self.push(
            OpKind::Call {
                callee: Callee::Direct(plan.finish()),
                args: vec![state],
                frame: None,
            },
            HirType::Void,
            origin.clone(),
        );
        self.terminate(Terminator::Jump {
            target: done,
            args: Vec::new(),
        });
        self.switch_to(done);
        self.push(OpKind::Release(state), HirType::Void, origin.clone());
        self.terminate(Terminator::Return(None));
        self.finish(
            plan.reaction(position),
            params,
            HirType::Void,
            origin,
            false,
        )
    }

    /// Count one fulfilment, and answer whether it was the last.
    fn one_fewer_owed(&mut self, state: ValueId, origin: &Origin) -> ValueId {
        let count = self.gathered_field(state, OWED, PAIR, origin);
        let one = self.push(OpKind::ConstInt(1), PAIR, origin.clone());
        let left = self.push(
            OpKind::Binary {
                op: BinOp::Sub,
                lhs: count,
                rhs: one,
            },
            PAIR,
            origin.clone(),
        );
        self.field_set(state, OWED, left, origin);
        let zero = self.push(OpKind::ConstInt(0), PAIR, origin.clone());
        self.push(
            OpKind::Binary {
                op: BinOp::Eq,
                lhs: left,
                rhs: zero,
            },
            HirType::Bool,
            origin.clone(),
        )
    }

    /// Build the result once, using every source's static payload type.
    fn lower_gathering_finish(
        &mut self,
        site: NodeId,
        plan: &Gathering,
    ) -> Result<Func, Diagnostic> {
        let origin = self.origin(site);
        let (state, params) = self.gathered_param(plan, &origin);
        let mut values = Vec::with_capacity(plan.slots.len());
        for ((payload, slot), field) in plan.payloads.iter().zip(&plan.slots).zip(SOURCES..) {
            let promise = self.gathered_field(state, field, promise_of(payload.clone()), &origin);
            let value = self
                .read_fulfilment(promise, payload, &origin)
                .unwrap_or_else(|| {
                    self.push(OpKind::ConstUndefined, HirType::Erased, origin.clone())
                });
            values.push(self.coerce(value, &slot.ty, site)?);
        }
        let built = self.allocate(plan.tuple_type(), &origin);
        for (field, value) in (0u32..).zip(values) {
            self.field_set(built, field, value, &origin);
        }
        let result = self.gathered_field(state, RESULT, plan.result_type(), &origin);
        self.fulfil_gathered(site, plan, result, built)?;
        self.terminate(Terminator::Return(None));
        Ok(self.finish(plan.finish(), params, HirType::Void, origin, false))
    }

    fn fulfil_gathered(
        &mut self,
        site: NodeId,
        plan: &Gathering,
        promise: ValueId,
        tuple: ValueId,
    ) -> Result<(), Diagnostic> {
        self.fulfil(
            site,
            &AsyncResult {
                promise,
                payload: plan.tuple_type(),
                absent: Absent::Impossible,
                written: None,
            },
            Some(tuple),
        )?;
        Ok(())
    }
}
