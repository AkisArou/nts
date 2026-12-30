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
//!   A [`ClosureSource::Gathering`] per element is the reaction the runtime
//!   would have been: it counts, and the last to settle reads each promise at
//!   its own type and builds the tuple.

use nts_semantic_schema::syntax;

use super::{
    Absent, ArrayFill, AsyncResult, BinOp, ClosureInfo, ClosureSource, Diagnostic, Facts, Field,
    Func, FuncBuilder, HirType, ManagedType, NodeId, OpKind, Origin, Param, ParamShape, Terminator,
    TypeId, ValueId, closure_names, closure_type,
    iterable_walks::Walk,
    promise_settlement::{erased_promise, reads_as},
    table_methods::walks_pairs,
};

/// Why a tuple gathered inside a generic is refused, for the reason a reaction
/// there is ([`super::promise_reactions`]).
const A_GATHERING_IN_A_GENERIC: &str = "a `Promise.all` of a tuple inside a generic function or class, whose copies \
                                        would each need their own reaction";

/// The fields of a gathering, which every element's shares but the first.
const SOURCE: u32 = 0;
const PROMISES: u32 = 1;
const OWED: u32 = 2;
const RESULT: u32 = 3;

/// Every `Promise.all` whose result is a tuple the program builds.
fn gathering_sites<'a>(probe: &'a FuncBuilder<'_>) -> impl Iterator<Item = NodeId> + 'a {
    (0..probe.snapshot.nodes.len())
        .map(|at| NodeId(u32::try_from(at).unwrap_or(u32::MAX)))
        .filter(|site| probe.gathered_tuple(*site).is_some())
}

/// Whether the program gathers a tuple anywhere, and so subscribes closures it
/// does not write: asked before they are made, for the slot they are called
/// through ([`needs_closure_slots`](super::needs_closure_slots)).
pub(super) fn gathers(probe: &FuncBuilder) -> bool {
    gathering_sites(probe).next().is_some()
}

/// The closure each gathering subscribes, appended to `closures`.
pub(super) fn gatherings(probe: &FuncBuilder, closures: &mut Vec<ClosureInfo>) {
    for site in gathering_sites(probe) {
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

/// What a gathering holds: the promise it is subscribed to, every promise, how
/// many have yet to be fulfilled, and the promise it settles.
fn gathering_fields(tuple: TypeId) -> Vec<Field> {
    [
        ("source", erased_promise()),
        ("promises", array_of(erased_promise())),
        ("owed", array_of(HirType::NUMBER)),
        (
            "result",
            promise_of(HirType::Managed(ManagedType::Object(tuple))),
        ),
    ]
    .into_iter()
    .map(|(name, ty)| Field {
        name: (name.to_owned()).into(),
        ty,
        readonly: true,
        declared_by: None,
        written: None,
    })
    .collect()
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
        if let Some(tuple) = self.gathered_tuple(id) {
            return self.gather(id, *only, tuple);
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

    /// `Promise.all` of a tuple: a promise of each element, and one reaction on
    /// each.
    fn gather(
        &mut self,
        id: NodeId,
        argument: NodeId,
        tuple: TypeId,
    ) -> Result<ValueId, Diagnostic> {
        let index = self
            .closures
            .iter()
            .position(|closure| closure.source == ClosureSource::Gathering && closure.node == id)
            .ok_or_else(|| self.unsupported(id, "a `Promise.all` of a tuple with no reaction"))?;
        if let Some(reason) = self.closures[index].refusal {
            return Err(self.unsupported(id, reason));
        }
        let Some(slot) = self.hierarchy.closure_slot else {
            return Err(
                self.unsupported(id, "a promise reaction in a program with no closure slot")
            );
        };
        let slots = self.layout_of(id, tuple)?.fields;
        let payloads = self.gathered_payloads(id, &slots)?;
        let origin = self.origin(id);
        let fields = gathering_fields(tuple);
        for field in &fields {
            self.materialize(id, &field.ty)?;
        }
        let values = self.gathered_values(id, argument, payloads.len(), &origin)?;
        let mut sources = Vec::with_capacity(values.len());
        for (value, payload) in values.into_iter().zip(&payloads) {
            let promise = self.as_a_promise(argument, value, payload)?;
            sources.push(self.promise_read_as(promise, erased_promise(), &origin));
        }
        let promises = self.array_of_promises(sources.clone(), erased_promise(), &origin);
        let one = self.push(OpKind::ConstFloat(1.0), HirType::NUMBER, origin.clone());
        let first = self.push(OpKind::ConstFloat(0.0), HirType::NUMBER, origin.clone());
        let owed = self.push(
            OpKind::ArrayNew {
                length: one,
                // Filled: its one element is stored below.
                fill: ArrayFill::Filled,
                region: None,
            },
            fields[OWED as usize].ty.clone(),
            origin.clone(),
        );
        #[allow(clippy::cast_precision_loss)]
        let count = self.push(
            OpKind::ConstFloat(sources.len() as f64),
            HirType::NUMBER,
            origin.clone(),
        );
        self.array_put(owed, first, count, &origin);
        let result = self.runtime_call(
            "nts_promise_new",
            Vec::new(),
            fields[RESULT as usize].ty.clone(),
            origin.clone(),
        );
        self.layouts.push(self.closure_layout(index, fields));
        self.used_closures.push(index);
        for source in sources {
            let reaction = self.allocate(
                HirType::Managed(ManagedType::Object(closure_type(index))),
                &origin,
            );
            for (field, value) in [
                (SOURCE, source),
                (PROMISES, promises),
                (OWED, owed),
                (RESULT, result),
            ] {
                self.field_set(reaction, field, value, &origin);
            }
            self.push(
                OpKind::PromiseSubscribe {
                    promise: source,
                    reaction,
                    slot,
                },
                HirType::Void,
                origin.clone(),
            );
        }
        Ok(result)
    }

    /// One element of a gathered tuple settled: a rejection rejects the result,
    /// and the last fulfilment builds the tuple and fulfils it.
    pub(super) fn lower_gathering(
        &mut self,
        index: usize,
        info: &ClosureInfo,
    ) -> Result<Func, Diagnostic> {
        let site = info.node;
        if let Some(reason) = info.refusal {
            return Err(self.unsupported(site, reason));
        }
        let Some(tuple) = self.gathered_tuple(site) else {
            return Err(self.unsupported(site, "a `Promise.all` of a tuple that is not one"));
        };
        let slots = self.layout_of(site, tuple)?.fields;
        let payloads = self.gathered_payloads(site, &slots)?;
        let (_, name) = closure_names(index);
        let receiver_ty = HirType::Managed(ManagedType::Object(closure_type(index)));
        let origin = self.origin(site);
        let receiver = self.push(OpKind::Param(0), receiver_ty.clone(), origin.clone());
        let params = vec![Param {
            name: "this".to_owned(),
            shape: ParamShape::Ordinary,
            ty: receiver_ty,
            origin: origin.clone(),
            known: Facts::TOP,
            written: None,
        }];
        let fields = gathering_fields(tuple);
        for field in &fields {
            self.materialize(site, &field.ty)?;
        }
        let [source, promises, owed, result] = [SOURCE, PROMISES, OWED, RESULT].map(|field| {
            self.push(
                OpKind::FieldGet {
                    object: receiver,
                    field,
                },
                fields[field as usize].ty.clone(),
                origin.clone(),
            )
        });
        self.layouts.push(self.closure_layout(index, fields));

        let [rejected, fulfilled, last, join] = [(); 4].map(|()| self.new_block());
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
        // The first rejection wins: settling a promise again does nothing.
        self.runtime_call(
            "nts_promise_reject_with",
            vec![result, source],
            HirType::Void,
            origin.clone(),
        );
        self.terminate(Terminator::Jump {
            target: join,
            args: Vec::new(),
        });
        self.switch_to(fulfilled);
        let none_owed = self.one_fewer_owed(owed, &origin);
        self.terminate(Terminator::Branch {
            cond: none_owed,
            then_target: last,
            then_args: Vec::new(),
            else_target: join,
            else_args: Vec::new(),
        });
        self.switch_to(last);
        let built = self.build_gathered(site, tuple, (promises, &payloads, &slots), &origin)?;
        self.fulfil(
            site,
            &AsyncResult {
                promise: result,
                payload: HirType::Managed(ManagedType::Object(tuple)),
                absent: Absent::Impossible,
                written: None,
            },
            Some(built),
        )?;
        self.terminate(Terminator::Jump {
            target: join,
            args: Vec::new(),
        });
        self.switch_to(join);
        self.terminate(Terminator::Return(None));
        Ok(self.finish(name, params, HirType::Void, origin, false))
    }

    /// Count one fulfilment, and answer whether it was the last.
    fn one_fewer_owed(&mut self, owed: ValueId, origin: &Origin) -> ValueId {
        let first = self.push(OpKind::ConstFloat(0.0), HirType::NUMBER, origin.clone());
        let count = self.push(
            OpKind::ArrayGet {
                array: owed,
                index: first,
                checked: true,
            },
            HirType::NUMBER,
            origin.clone(),
        );
        let one = self.push(OpKind::ConstFloat(1.0), HirType::NUMBER, origin.clone());
        let left = self.push(
            OpKind::Binary {
                op: BinOp::Sub,
                lhs: count,
                rhs: one,
            },
            HirType::NUMBER,
            origin.clone(),
        );
        self.array_put(owed, first, left, origin);
        self.push(
            OpKind::Binary {
                op: BinOp::Eq,
                lhs: left,
                rhs: first,
            },
            HirType::Bool,
            origin.clone(),
        )
    }

    /// The tuple, each promise read at what it settles with.
    fn build_gathered(
        &mut self,
        site: NodeId,
        tuple: TypeId,
        (promises, payloads, slots): (ValueId, &[HirType], &[Field]),
        origin: &Origin,
    ) -> Result<ValueId, Diagnostic> {
        let mut values = Vec::with_capacity(slots.len());
        for (at, (payload, slot)) in payloads.iter().zip(slots).enumerate() {
            #[allow(clippy::cast_precision_loss)]
            let at = self.push(
                OpKind::ConstFloat(at as f64),
                HirType::NUMBER,
                origin.clone(),
            );
            let promise = self.push(
                OpKind::ArrayGet {
                    array: promises,
                    index: at,
                    checked: true,
                },
                erased_promise(),
                origin.clone(),
            );
            let promise = self.promise_read_as(promise, promise_of(payload.clone()), origin);
            let value = self
                .read_fulfilment(promise, payload, origin)
                .unwrap_or_else(|| {
                    self.push(OpKind::ConstUndefined, HirType::Erased, origin.clone())
                });
            values.push(self.coerce(value, &slot.ty, site)?);
        }
        let built = self.allocate(HirType::Managed(ManagedType::Object(tuple)), origin);
        for (field, value) in (0u32..).zip(values) {
            self.field_set(built, field, value, origin);
        }
        Ok(built)
    }
}
