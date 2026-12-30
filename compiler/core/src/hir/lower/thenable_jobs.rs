//! Recognize thenables and emit the jobs that assimilate and resolve them.

use super::{
    Absent, AsyncResult, BlockId, Callee, ClassTest, ClosureEntry, ClosureInfo, ClosureSource,
    Diagnostic, Exit, Facts, Field, Func, FuncBuilder, Handler, Hierarchy, HirType, Layout,
    ManagedType, MemberKey, MethodAccessor, NodeId, OpKind, Origin, PAIR, Param, ParamShape,
    RAISING_SUFFIX, SemanticSnapshot, Terminator, TypeId, TypeKind, ValueId, binding_thens,
    closure_names, closure_type, erased_promise, in_a_slot, instantiation_suffix,
    is_anonymous_shape, is_generic_function, named, parameters_of, signature_key, syntax,
};
use nts_semantic_schema::{Accessor, MemberKind, PropertyRecord};

/// Which `then` a [`ClosureSource::Job`] calls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Then {
    /// A class's own method, through the ordinary dispatch: a subclass that
    /// overrides it is the one called.
    Method(TypeId),
    /// A callable already read from the receiver's getter, saved in the job.
    Getter(TypeId, TypeId),
    /// The function a binding's `then` names with `@ntsCall`, called with
    /// the thenable as its first argument. The job's node is the function.
    ///
    /// A binding's type -- a Windows Runtime `IAsyncOperation<T>` -- is a
    /// foreign handle, which has no class a run-time test could ask for: two
    /// specialisations are one handle type. So such a job is chosen from the
    /// *checker's* type at the resolve site, statically, and is never a
    /// candidate of the `instanceof` chain.
    Function,
}

/// What resolving a promise with an instance of one class does.
///
/// The specification's promise resolve function reads `then` off the value at
/// run time and, where it is callable, queues `NewPromiseResolveThenableJob`
/// -- which is how `await x` and `return x` and `resolve(x)` all come to call a
/// thenable's `then`. The program is closed, so which classes answer that
/// question is known before anything is lowered. [`thenables`] is the one
/// census of it, and every resolve site reads its answer rather than deriving
/// one.
///
/// **What a site does with a candidate depends on whether it proves the
/// value is one.** A site whose static type is the class or below it resolves
/// only with instances of it, and reports [`Self::Refused`] at compile time.
/// A site that merely *could* receive one -- an
/// erased value, or a class below the static type -- decides when the value
/// arrives, as the specification's own `Get(x, "then")` does. Refusing those
/// would refuse every `await` of an `unknown` in a program that declares one
/// awkward `then` anywhere.
#[derive(Clone, Debug)]
pub(super) enum Thenable {
    /// Resolved through the job at this closure index.
    Job(usize),
    /// Read the getter during resolution. Only invocation of its result is a job.
    Getter {
        declaration: NodeId,
        raises: bool,
        job: Option<usize>,
    },
    /// A `then` no job can call, and why: refused where a site proves it, and
    /// where it is merely possible, a named stop (`nts_refused`) if one
    /// arrives.
    Refused(&'static str),
}

/// A throw from `then` needs a raising entry so resolution can reject with it.
const RAISING_THEN: &str = "a thenable whose `then` can throw: no raising entry can carry its exception to promise resolution";

/// The census's two tables: the classes a resolve site tests for at run
/// time, and the binding `then`s it finds from the checker's type.
#[derive(Clone, Debug, Default)]
pub(super) struct Thenables {
    /// By the class that declares `then`.
    pub(super) classes: rustc_hash::FxHashMap<TypeId, Thenable>,
    /// By the `@ntsCall` method signature a binding declares `then` with.
    pub(super) signatures: rustc_hash::FxHashMap<NodeId, Thenable>,
}

/// A thenable job's fields: the thenable, and the promise it resolves.
fn thenable_job_fields(thenable: HirType) -> Vec<Field> {
    vec![
        Field {
            name: ("thenable".to_owned()).into(),
            ty: thenable,
            readonly: true,
            declared_by: None,
            written: None,
        },
        Field {
            name: ("promise".to_owned()).into(),
            ty: erased_promise(),
            readonly: true,
            declared_by: None,
            written: None,
        },
    ]
}

/// A module job's one field: the import's promise.
pub(super) fn module_job_fields(promise: HirType) -> Vec<Field> {
    vec![Field {
        name: ("promise".to_owned()).into(),
        ty: promise,
        readonly: true,
        declared_by: None,
        written: None,
    }]
}

/// A resolving function's fields: the promise, and which pair it is.
fn resolving_function_fields() -> Vec<Field> {
    vec![
        Field {
            name: ("promise".to_owned()).into(),
            ty: erased_promise(),
            readonly: true,
            declared_by: None,
            written: None,
        },
        Field {
            name: ("pair".to_owned()).into(),
            ty: PAIR,
            readonly: true,
            declared_by: None,
            written: None,
        },
    ]
}

/// Every class a promise can be resolved with through its `then`, and the
/// closures that do it: for each, a [`ClosureSource::Job`] and the
/// [`ClosureSource::Resolving`] pair it hands `then`, appended to `closures`.
///
/// Classes that *declare* `then` only. A subclass that inherits one is an
/// instance of the class that declared it, whose job dispatches -- so it needs
/// no job of its own, and one that overrides `then` declares it.
pub(super) fn thenables(
    snapshot: &SemanticSnapshot,
    probe: &FuncBuilder,
    hierarchy: &Hierarchy,
    throwing: &rustc_hash::FxHashSet<u32>,
    raising: &rustc_hash::FxHashSet<NodeId>,
    closures: &mut Vec<ClosureInfo>,
) -> Thenables {
    let mut found = rustc_hash::FxHashMap::default();
    // Sorted, so one compiler on one input numbers the closures one way.
    let mut classes: Vec<TypeId> = hierarchy
        .name
        .keys()
        .copied()
        .filter(|class| !hierarchy.faces.contains(class))
        .collect();
    classes.sort_unstable_by_key(|class| class.0);
    for class in classes {
        let Some(TypeKind::Object { properties }) = snapshot
            .types
            .get(class.0 as usize)
            .map(|record| &record.kind)
        else {
            continue;
        };
        let Some(then) = properties
            .iter()
            .find(|property| property.name.is_name("then"))
        else {
            continue;
        };
        let answer = match then.kind {
            nts_semantic_schema::MemberKind::Method
                if hierarchy.declares_itself(class, &MemberKey::named("then")) =>
            {
                match then.declaration {
                    Some(method) => {
                        class_thenable(probe, hierarchy, class, method, throwing, raising, closures)
                    }
                    None => Thenable::Refused("a thenable whose `then` has no declaration to call"),
                }
            }
            // Inherited: the declaring class's job covers it.
            nts_semantic_schema::MemberKind::Method => continue,
            // **Refused rather than skipped**, because skipping is a wrong
            // answer: the specification calls a `then` whatever kind of member
            // holds it, and a site resolving with one of these would fulfil
            // with the object where node calls it.
            MemberKind::Accessor(Accessor::Get | Accessor::GetSet) => {
                let key = MemberKey {
                    key: then.name.clone(),
                    accessor: MethodAccessor::Get,
                };
                if !hierarchy.declares_itself(class, &key) {
                    continue;
                }
                getter_thenable(probe, hierarchy, class, then, throwing, raising, closures)
            }
            MemberKind::Accessor(Accessor::Set) => continue,
            nts_semantic_schema::MemberKind::Field => Thenable::Refused(
                "a thenable whose `then` is a field holding a function, which a job would call through the field rather than a method",
            ),
        };
        found.insert(class, answer);
    }
    let signatures = binding_thenables(snapshot, probe, throwing, closures);
    Thenables {
        classes: found,
        signatures,
    }
}

/// Every `then` a binding declares with `@ntsCall`, by its signature, and
/// the job for the function it names.
///
/// A Windows Runtime async operation is the case this is for: its binding
/// declares `then` on each specialisation, naming a function the binder
/// wrote beside it that subscribes `Completed` -- so `await operation` is the
/// operation itself awaited, as C# awaits it, rather than a second name for
/// it that returns a promise. In source order, so the closures are numbered
/// one way.
fn binding_thenables(
    snapshot: &SemanticSnapshot,
    probe: &FuncBuilder,
    throwing: &rustc_hash::FxHashSet<u32>,
    closures: &mut Vec<ClosureInfo>,
) -> rustc_hash::FxHashMap<NodeId, Thenable> {
    let mut found = rustc_hash::FxHashMap::default();
    for at in 0..snapshot.nodes.len() {
        let signature = NodeId(u32::try_from(at).unwrap_or(u32::MAX));
        if probe.kind_of(signature) != Some(syntax::METHOD_SIGNATURE)
            || probe.member_name(signature).as_deref() != Some("then")
        {
            continue;
        }
        let Some(name) = probe
            .node(signature)
            .native
            .as_ref()
            .and_then(|native| native.call.clone())
        else {
            continue;
        };
        let mut named = (0..snapshot.nodes.len())
            .map(|at| NodeId(u32::try_from(at).unwrap_or(u32::MAX)))
            .filter(|node| {
                probe.kind_of(*node) == Some(syntax::FUNCTION_DECLARATION)
                    && probe.has_a_body(*node)
                    && probe.declared_name(*node).as_deref() == Some(name.as_str())
            });
        let answer = match (named.next(), named.next()) {
            (Some(function), None) => {
                let callbacks: Vec<NodeId> =
                    parameters_of(probe, function).into_iter().skip(1).collect();
                if declaration_raises(snapshot, function, throwing) {
                    Thenable::Refused(RAISING_THEN)
                } else {
                    thenable_job(
                        snapshot,
                        Then::Function,
                        function,
                        &written_callbacks(&callbacks),
                        false,
                        closures,
                    )
                }
            }
            (None, _) => Thenable::Refused(
                "a binding's `then` whose @ntsCall names a function this program does not define",
            ),
            (Some(_), Some(_)) => Thenable::Refused(
                "a binding's `then` whose @ntsCall names a function this program defines twice",
            ),
        };
        found.insert(signature, answer);
    }
    found
}

/// The job for one class's `then`, and its resolving functions, or why there
/// can be none.
fn class_thenable(
    probe: &FuncBuilder,
    hierarchy: &Hierarchy,
    class: TypeId,
    method: NodeId,
    throwing: &rustc_hash::FxHashSet<u32>,
    raising: &rustc_hash::FxHashSet<NodeId>,
    closures: &mut Vec<ClosureInfo>,
) -> Thenable {
    // Each refusal says which gap it is, because they are cleared by different
    // work, and a reader clearing one must not take the sentence for another.
    let snapshot = probe.snapshot;
    if named(snapshot, class).is_none() || is_anonymous_shape(snapshot, class) {
        // Literals of one shape share a layout, and `instanceof` is a test of
        // the layout -- so it could not say whose `then` to call.
        return Thenable::Refused(
            "an object literal with a `then` method, whose layout another literal of the same shape can share",
        );
    }
    if !instantiation_suffix(snapshot, class).is_empty() {
        return Thenable::Refused(
            "a thenable generic class: its `then` has a copy per instantiation, and the job is one per declaration",
        );
    }
    let raises = declaration_raises(snapshot, method, throwing);
    if raises && !can_catch_then(hierarchy, class, &MemberKey::named("then"), method, raising) {
        return Thenable::Refused(RAISING_THEN);
    }
    let callbacks = parameters_of(probe, method);
    thenable_job(
        snapshot,
        Then::Method(class),
        method,
        &written_callbacks(&callbacks),
        raises,
        closures,
    )
}

fn getter_thenable(
    probe: &FuncBuilder,
    hierarchy: &Hierarchy,
    class: TypeId,
    then: &PropertyRecord,
    throwing: &rustc_hash::FxHashSet<u32>,
    raising: &rustc_hash::FxHashSet<NodeId>,
    closures: &mut Vec<ClosureInfo>,
) -> Thenable {
    let Some(declaration) = then.declaration else {
        return Thenable::Refused("a thenable getter with no declaration");
    };
    let snapshot = probe.snapshot;
    let raises = declaration_raises(snapshot, declaration, throwing);
    let key = MemberKey {
        key: then.name.clone(),
        accessor: MethodAccessor::Get,
    };
    if raises && !can_catch_then(hierarchy, class, &key, declaration, raising) {
        return Thenable::Refused(RAISING_THEN);
    }
    let Some((parameters, _)) = signature_key(snapshot, then.ty) else {
        if matches!(snapshot.types[then.ty.0 as usize].kind, TypeKind::Never) {
            return Thenable::Getter {
                declaration,
                raises,
                job: None,
            };
        }
        return Thenable::Refused("a thenable getter whose callable type is not known");
    };
    if !hierarchy.closures_carry {
        return Thenable::Refused("a thenable getter whose callable has no raising entry");
    }
    let callbacks: Vec<_> = parameters
        .into_iter()
        .map(|ty| (declaration, Some(ty)))
        .collect();
    match thenable_job(
        snapshot,
        Then::Getter(class, then.ty),
        declaration,
        &callbacks,
        true,
        closures,
    ) {
        Thenable::Job(job) => Thenable::Getter {
            declaration,
            raises,
            job: Some(job),
        },
        refused => refused,
    }
}

fn declaration_raises(
    snapshot: &SemanticSnapshot,
    declaration: NodeId,
    throwing: &rustc_hash::FxHashSet<u32>,
) -> bool {
    throwing.iter().any(|&symbol| {
        snapshot.symbols[symbol as usize]
            .declarations
            .contains(&declaration)
    })
}

fn can_catch_then(
    hierarchy: &Hierarchy,
    class: TypeId,
    key: &MemberKey,
    declaration: NodeId,
    raising: &rustc_hash::FxHashSet<NodeId>,
) -> bool {
    if hierarchy.overridden(class, key) {
        hierarchy.slot_for(class, key, true).is_some()
    } else {
        raising.contains(&declaration)
    }
}

fn written_callbacks(parameters: &[NodeId]) -> Vec<(NodeId, Option<TypeId>)> {
    parameters.iter().map(|&node| (node, None)).collect()
}

/// The job that calls `then` -- a method, or a binding's function -- and the
/// resolving functions it hands it, or why there can be none. `parameters`
/// are the callbacks: all of a method's, and a function's after its receiver.
fn thenable_job(
    snapshot: &SemanticSnapshot,
    calls: Then,
    declaration: NodeId,
    parameters: &[(NodeId, Option<TypeId>)],
    raises: bool,
    closures: &mut Vec<ClosureInfo>,
) -> Thenable {
    if is_generic_function(snapshot, declaration) {
        return Thenable::Refused(
            "a thenable whose `then` is generic: a job calls one copy of it, and which copy a generic method needs is \
             chosen at a call site the job does not have",
        );
    }
    if parameters.len() > 2 {
        return Thenable::Refused(
            "a thenable whose `then` takes more than the two callbacks a job passes it",
        );
    }
    // Each parameter is the resolving function it will be handed, so each has
    // to be typed as a function: the resolving function's signature is that
    // type's, which is what makes the call `then` makes the call it built.
    let is_function = |&(parameter, signature): &(NodeId, Option<TypeId>)| {
        signature
            .or_else(|| snapshot.node_types.get(&parameter).copied())
            .is_some_and(|ty| signature_key(snapshot, ty).is_some())
    };
    if !parameters.iter().all(is_function) {
        return Thenable::Refused(
            "a thenable whose `then` takes a callback not typed as a function",
        );
    }
    let job = closures.len();
    let mut next = job + 1;
    let mut resolving = |at: usize| {
        parameters.get(at).map(|_| {
            let index = next;
            next += 1;
            index
        })
    };
    let resolve = resolving(0);
    let reject = resolving(1);
    closures.push(ClosureInfo {
        source: ClosureSource::Job {
            calls,
            raises,
            resolve,
            reject,
        },
        ..ClosureInfo::as_written(declaration)
    });
    for (&(parameter, signature), rejects) in parameters.iter().zip([false, true]) {
        closures.push(ClosureInfo {
            source: ClosureSource::Resolving {
                rejects,
                executor: false,
                signature,
            },
            ..ClosureInfo::as_written(parameter)
        });
    }
    Thenable::Job(job)
}

impl FuncBuilder<'_> {
    /// `NewPromiseResolveThenableJob`: `x.then(resolve, reject)`, where `x` is
    /// the thenable a promise was resolved with.
    ///
    /// Its fields are the thenable and the promise, which the resolve site
    /// wrote. The resolving functions are made here, when the job runs rather
    /// than when it was queued, because that is where the specification makes
    /// them -- and their pair is the promise's `nts_promise_pair` now, which is
    /// the one after the use that queued this.
    pub(super) fn lower_thenable_job(
        &mut self,
        index: usize,
        declaration: NodeId,
        calls: Then,
        raises: bool,
        resolving: [Option<usize>; 2],
    ) -> Result<Func, Diagnostic> {
        let (_, name) = closure_names(index);
        let receiver_ty = HirType::Managed(ManagedType::Object(closure_type(index)));
        let origin = self.origin(declaration);
        let receiver = self.push(OpKind::Param(0), receiver_ty.clone(), origin.clone());
        let params = vec![Param {
            name: "this".to_owned(),
            shape: ParamShape::Ordinary,
            ty: receiver_ty,
            origin: origin.clone(),
            known: Facts::TOP,
            written: None,
        }];
        let thenable_ty = self.thenable_type(index)?;
        let layout = self.thenable_job_layout(index, thenable_ty.clone())?;
        self.layouts.push(layout);
        let thenable = self.push(
            OpKind::FieldGet {
                object: receiver,
                field: 0,
            },
            thenable_ty,
            origin.clone(),
        );
        let promise = self.push(
            OpKind::FieldGet {
                object: receiver,
                field: 1,
            },
            erased_promise(),
            origin.clone(),
        );
        let pair = self.runtime_call("nts_promise_pair", vec![promise], PAIR, origin.clone());

        let call = |this: &mut Self| {
            this.call_then(
                declaration,
                calls,
                raises,
                [receiver, thenable],
                [promise, pair],
                resolving,
            )
        };
        if raises {
            let done = self.new_block();
            self.reject_raised(declaration, promise, Some(pair), done, call)?;
            self.jump_to(done);
            self.switch_to(done);
        } else {
            call(self)?;
        }
        self.terminate(Terminator::Return(None));
        Ok(self.finish(name, params, HirType::Void, origin, false))
    }

    fn call_then(
        &mut self,
        declaration: NodeId,
        calls: Then,
        raises: bool,
        [receiver, thenable]: [ValueId; 2],
        [promise, pair]: [ValueId; 2],
        resolving: [Option<usize>; 2],
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(declaration);
        if let Then::Getter(_, callable) = calls {
            let ty = self
                .represent(callable)
                .ok_or_else(|| self.unrepresentable(declaration, "a `then` getter result"))?;
            let method = self.push(
                OpKind::FieldGet {
                    object: receiver,
                    field: 2,
                },
                ty,
                origin.clone(),
            );
            let slot = self.hierarchy.raising_call_slot.ok_or_else(|| {
                self.unsupported(
                    declaration,
                    "a thenable getter whose callable has no raising entry",
                )
            })?;
            let mut args = vec![method];
            for callback in resolving.into_iter().flatten() {
                args.push(self.resolving_function(callback, promise, pair, &origin));
            }
            return self.call_a_closure_entry(
                declaration,
                ClosureEntry(slot),
                Some(thenable),
                args,
                &HirType::Erased,
            );
        }
        // A named `then` uses the ordinary method or binding ABI.
        let (callee, receiver_param, parameters, returns) = match calls {
            Then::Method(class) => {
                let (parameters, returns) = self.method_signature(declaration)?;
                let suffix = if raises { RAISING_SUFFIX } else { "" };
                (
                    self.method_callee(declaration, class, &MemberKey::named("then"), suffix)?,
                    None,
                    parameters,
                    returns,
                )
            }
            Then::Function => {
                let function = self
                    .qualified
                    .get(&declaration)
                    .cloned()
                    .or_else(|| self.declared_name(declaration))
                    .ok_or_else(|| {
                        self.unsupported(declaration, "an @ntsCall function with no name")
                    })?;
                let mut types = Vec::new();
                for parameter in parameters_of(self, declaration) {
                    types.push(self.type_of(parameter).ok_or_else(|| {
                        self.unrepresentable(parameter, "an @ntsCall function parameter")
                    })?);
                }
                let returns = self.return_type_of(declaration)?;
                let receiver_param = (!types.is_empty()).then(|| types.remove(0));
                (Callee::Direct(function), receiver_param, types, returns)
            }
            Then::Getter(..) => unreachable!("handled above"),
        };
        let mut args = vec![match receiver_param {
            Some(ty) => self.coerce(thenable, &ty, declaration)?,
            None => thenable,
        }];
        for (function, parameter) in resolving.into_iter().flatten().zip(&parameters) {
            let object = self.resolving_function(function, promise, pair, &origin);
            args.push(self.coerce(object, parameter, declaration)?);
        }
        for ty in parameters.iter().chain([&returns]) {
            self.materialize(declaration, ty)?;
        }
        // For a method, the ordinary dispatch, so a subclass that overrides
        // `then` is the one called: the job is per declaring class, and the
        // value may be below it.
        Ok(self.push(
            OpKind::Call {
                callee,
                args,
                frame: None,
            },
            returns,
            origin.clone(),
        ))
    }

    fn reject_raised(
        &mut self,
        at: NodeId,
        promise: ValueId,
        pair: Option<ValueId>,
        done: BlockId,
        call: impl FnOnce(&mut Self) -> Result<ValueId, Diagnostic>,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(at);
        let entry = self.bindings.clone();
        self.exits.push(Exit::Handler(Handler::empty()));
        let answered = call(self);
        if answered.is_ok() {
            self.emit_the_raise_test(&origin);
        }
        let Some(Exit::Handler(frame)) = self.exits.pop() else {
            unreachable!("the thenable call opened a handler")
        };
        let answered = answered?;
        if let Some(caught) = frame.block {
            let carry_on = self.current;
            self.lower_arm(|this| {
                let thrown = this.open_handler(caught, &frame, &entry, &origin);
                this.switch_to(caught);
                if let Some(pair) = pair {
                    let live = this.claim_resolution(promise, pair, &origin);
                    let (reject, already_resolved) = this.split_on(live);
                    this.switch_to(already_resolved);
                    this.jump_to(done);
                    this.switch_to(reject);
                }
                this.reject_with(at, promise, Some(thrown))?;
                this.jump_to(done);
                Ok(())
            })?;
            self.switch_to(carry_on);
        }
        Ok(answered)
    }

    fn claim_resolution(&mut self, promise: ValueId, pair: ValueId, origin: &Origin) -> ValueId {
        self.runtime_call(
            "nts_promise_claim",
            vec![promise, pair],
            HirType::Bool,
            origin.clone(),
        )
    }

    fn thenable_job_layout(&self, job: usize, receiver: HirType) -> Result<Layout, Diagnostic> {
        let mut fields = thenable_job_fields(receiver);
        let info = &self.closures[job];
        if let ClosureSource::Job {
            calls: Then::Getter(_, callable),
            ..
        } = info.source
        {
            let ty = self
                .represent(callable)
                .ok_or_else(|| self.unrepresentable(info.node, "a `then` getter result"))?;
            fields.push(Field {
                name: "callable".into(),
                ty,
                readonly: true,
                declared_by: None,
                written: None,
            });
        }
        Ok(self.closure_layout(job, fields))
    }

    /// What a job holds its thenable as: an instance of the class whose
    /// `then` it calls, or what the named function takes as its receiver.
    /// Both sides of the job's layout ask this, so they agree by construction.
    fn thenable_type(&self, job: usize) -> Result<HirType, Diagnostic> {
        let info = &self.closures[job];
        match info.source {
            ClosureSource::Job {
                calls: Then::Method(class) | Then::Getter(class, _),
                ..
            } => Ok(HirType::Managed(ManagedType::Object(class))),
            ClosureSource::Job {
                calls: Then::Function,
                ..
            } => parameters_of(self, info.node)
                .first()
                .and_then(|receiver| self.type_of(*receiver))
                .ok_or_else(|| {
                    self.unsupported(
                        info.node,
                        "an @ntsCall `then` function that takes no receiver",
                    )
                }),
            _ => Err(self.unsupported(info.node, "a thenable job that is not one")),
        }
    }

    /// One of a promise's resolving functions, as a value: the closure a job
    /// hands `then`, and an executor's parameter that something reads.
    pub(super) fn resolving_function(
        &mut self,
        index: usize,
        promise: ValueId,
        pair: ValueId,
        origin: &Origin,
    ) -> ValueId {
        let object = self.allocate(
            HirType::Managed(ManagedType::Object(closure_type(index))),
            origin,
        );
        self.field_set(object, 0, promise, origin);
        self.field_set(object, 1, pair, origin);
        self.layouts
            .push(self.closure_layout(index, resolving_function_fields()));
        self.used_closures.push(index);
        object
    }

    /// A resolving function's body: if its pair is unspent, resolve the promise
    /// with what it was called with, or reject it.
    ///
    /// Its signature is the `then` parameter's function type, exactly: `then`
    /// calls it as that type says, directly once specialisation has seen it and
    /// through the closure slot otherwise, and a body built from its own
    /// opinion of the signature would be called with somebody else's. So the
    /// parameters are the type's, the first is the value, and it returns what
    /// the type returns -- `undefined` of it.
    ///
    /// Resolving is `settle`, the one resolve procedure, recursively: a
    /// thenable handed to `onFulfilled` is resolved through its own job, as the
    /// specification does.
    #[expect(clippy::too_many_lines, reason = "over 100 lines once formatted")]
    pub(super) fn lower_resolving_function(
        &mut self,
        index: usize,
        info: &ClosureInfo,
        rejects: bool,
        executor: bool,
    ) -> Result<Func, Diagnostic> {
        let parameter = info.node;
        let (_, name) = closure_names(index);
        let receiver_ty = HirType::Managed(ManagedType::Object(closure_type(index)));
        let origin = self.origin(parameter);
        let receiver = self.push(OpKind::Param(0), receiver_ty.clone(), origin.clone());
        let mut params = vec![Param {
            name: "this".to_owned(),
            shape: ParamShape::Ordinary,
            ty: receiver_ty,
            origin: origin.clone(),
            known: Facts::TOP,
            written: None,
        }];
        self.layouts
            .push(self.closure_layout(index, resolving_function_fields()));
        let function = info.signature_type(self.snapshot);
        let Some((arguments, returned)) = function.and_then(|ty| signature_key(self.snapshot, ty))
        else {
            return Err(
                self.unsupported(parameter, "a thenable's callback not typed as a function")
            );
        };
        let mut values = Vec::new();
        for (at, argument) in arguments.iter().enumerate() {
            // As `lower_param` types a parameter, so the call `then` makes and
            // this signature agree: a `void` one is erased, see `in_a_slot`.
            let ty = self.represent(*argument).map(in_a_slot).ok_or_else(|| {
                self.unrepresentable(parameter, "a thenable callback's parameter")
            })?;
            self.materialize(parameter, &ty)?;
            let position = u32::try_from(at + 1).unwrap_or(u32::MAX);
            values.push(self.push(OpKind::Param(position), ty.clone(), origin.clone()));
            params.push(Param {
                name: if at == 0 {
                    if rejects { "reason" } else { "value" }.to_owned()
                } else {
                    format!("unused{at}")
                },
                shape: ParamShape::Ordinary,
                ty,
                origin: origin.clone(),
                known: Facts::TOP,
                written: None,
            });
        }
        let returns = self
            .represent(returned)
            .ok_or_else(|| self.unrepresentable(parameter, "a thenable callback's result"))?;
        let answers = match returns {
            HirType::Void => false,
            HirType::Erased => true,
            _ => {
                return Err(self.unsupported(
                    parameter,
                    "a thenable's callback declared to return something other than `void` or `unknown`, which \
                     a resolving function has no value of",
                ));
            }
        };

        let promise = self.push(
            OpKind::FieldGet {
                object: receiver,
                field: 0,
            },
            erased_promise(),
            origin.clone(),
        );
        let pair = self.push(
            OpKind::FieldGet {
                object: receiver,
                field: 1,
            },
            PAIR,
            origin.clone(),
        );
        let live = self.claim_resolution(promise, pair, &origin);
        let settles = self.new_block();
        let join = self.new_block();
        self.terminate(Terminator::Branch {
            cond: live,
            then_target: settles,
            then_args: Vec::new(),
            else_target: join,
            else_args: Vec::new(),
        });
        self.switch_to(settles);
        let value = values.first().copied();
        if rejects {
            let reason = match value {
                Some(reason) if !executor && !self.values[reason.0 as usize].ty.is_managed() => {
                    Some(self.coerce(reason, &HirType::Erased, parameter)?)
                }
                None if !executor => {
                    Some(self.push(OpKind::ConstUndefined, HirType::Erased, origin.clone()))
                }
                reason => reason,
            };
            self.reject_with(parameter, promise, reason)?;
        } else {
            // **At what `then` delivers**: this function's own parameter type,
            // which `check_delivery` held the promise's payload to at the
            // resolve site. So the promise is settled as a promise of that
            // type is -- a counted handle boxed, a number as a number -- and
            // the reader at the `await`, chosen from the same type, reads it.
            // Settling through the tag instead would store a handle as an
            // erased handle where that reader expects the box.
            //
            // **Except a thenable delivered**, which is resolved in turn
            // through its own job: what finally arrives is decided by *its*
            // `then`, not by this parameter's type, so the promise is held
            // erased and the reader asks the tag -- the same step aside
            // `check_delivery` makes.
            let delivered = value.map_or(HirType::Void, |value| {
                self.values[value.0 as usize].ty.clone()
            });
            //
            // An executor's settles the promise it was written for, whose
            // payload its `new Promise` says.
            let payload = if executor {
                match self.executor_promise_type(parameter) {
                    Some(HirType::Managed(ManagedType::Promise(payload))) => *payload,
                    _ => return Err(self.unrepresentable(parameter, "an executor's promise")),
                }
            } else if self.thenable_candidates(&delivered).is_empty() {
                delivered
            } else {
                HirType::Erased
            };
            // A promise is never absent.
            let erased = self.erased(promise, Absent::Impossible, &origin);
            let promise = self.push(
                OpKind::unerase(erased),
                HirType::Managed(ManagedType::Promise(Box::new(payload.clone()))),
                origin.clone(),
            );
            self.settle(
                parameter,
                &AsyncResult {
                    promise,
                    payload,
                    absent: match self.executor_promise(parameter) {
                        Some(promise) if executor => self.settles_absent(promise),
                        _ => Absent::Impossible,
                    },
                    written: None,
                },
                value,
            )?;
        }
        self.terminate(Terminator::Jump {
            target: join,
            args: Vec::new(),
        });
        self.switch_to(join);
        let answer =
            answers.then(|| self.push(OpKind::ConstUndefined, HirType::Erased, origin.clone()));
        self.terminate(Terminator::Return(answer));
        Ok(self.finish(name, params, returns, origin, false))
    }

    pub(super) fn settled_promise(
        &mut self,
        id: NodeId,
        arguments: &[NodeId],
        rejecting: bool,
    ) -> Result<ValueId, Diagnostic> {
        let ty = self
            .type_of(id)
            .ok_or_else(|| self.unrepresentable(id, "a `Promise` this compiler can settle"))?;
        let HirType::Managed(ManagedType::Promise(payload)) = ty.clone() else {
            return Err(self.unrepresentable(id, "a `Promise.resolve` result"));
        };
        let value = match arguments {
            [] => None,
            [only] => Some(self.lower_expression(*only)?),
            // `Promise.resolve(v, extra)` is not a thing the signature admits,
            // so reaching here means the shape is not what this reads.
            _ => return Err(self.unsupported(id, "a `Promise` call with this many arguments")),
        };
        if let Some(value) = value
            && !rejecting
            && [&HirType::Erased, &ty].contains(&&self.values[value.0 as usize].ty)
        {
            return self.as_a_promise(id, value, &payload);
        }
        let origin = self.origin(id);
        let promise = self.runtime_call("nts_promise_new", Vec::new(), ty, origin);
        if rejecting {
            // Through `reject_with`, which is the one place that knows an
            // erased reason takes a different helper. This was the fourth copy
            // of that decision and the second that got it wrong.
            self.reject_with(id, promise, value)?;
            return Ok(promise);
        }
        let result = AsyncResult {
            promise,
            payload: *payload,
            absent: self.settles_absent(id),
            written: None,
        };
        self.settle(id, &result, value)?;
        Ok(promise)
    }

    /// The thenable half of the resolve procedure. Where `value` can be an
    /// instance of a class that declares `then`, ask which, and queue that
    /// class's job instead of fulfilling. `None` where its type rules every
    /// thenable out, which is almost everywhere and costs nothing.
    ///
    /// **A test per candidate, most-derived first**, each an `InstanceOf` of
    /// the class and everything under it, and a value none of them matches is
    /// fulfilled as before. A type that declares `then` itself is a candidate
    /// like any other rather than a jump straight to its job, because a
    /// reference of that type can still be `null`, which is not a thenable.
    ///
    /// A candidate the census refused refuses *here*, at the site that reaches
    /// it: the census knows why and the site knows whether, and a site that
    /// did not ask would fulfil with the object where node calls its `then`.
    pub(super) fn settle_through_thenables(
        &mut self,
        id: NodeId,
        result: &AsyncResult,
        value: ValueId,
    ) -> Result<Option<ValueId>, Diagnostic> {
        let origin = self.origin(id);
        if let Some(job) = self.binding_thenable(id)? {
            self.check_delivery(id, job, &result.payload)?;
            self.queue_thenable_job(id, job, value, result.promise, None, &origin)?;
        } else {
            let arms = self.thenable_arms(id, result, value)?;
            if arms.is_empty() {
                return Ok(None);
            }
            self.dispatch_thenable(id, result, value, arms, &origin)?;
        }
        Ok(Some(self.push(
            OpKind::ConstUndefined,
            HirType::Void,
            origin,
        )))
    }

    fn thenable_arms(
        &self,
        id: NodeId,
        result: &AsyncResult,
        value: ValueId,
    ) -> Result<Vec<(TypeId, Thenable)>, Diagnostic> {
        let ty = &self.values[value.0 as usize].ty;
        let mut arms = Vec::new();
        for class in self.thenable_candidates(ty) {
            let Some(arm) = self.thenables.classes.get(&class) else {
                continue;
            };
            match *arm {
                Thenable::Job(job) | Thenable::Getter { job: Some(job), .. } => {
                    self.check_delivery(id, job, &result.payload)?;
                }
                Thenable::Refused(reason)
                    if matches!(ty, HirType::Managed(ManagedType::Object(declared))
                        if self.hierarchy.descends_from(*declared, class)) =>
                {
                    return Err(self.unsupported(id, &format!("resolving a promise with {reason}")));
                }
                _ => {}
            }
            arms.push((class, arm.clone()));
        }
        Ok(arms)
    }

    fn dispatch_thenable(
        &mut self,
        id: NodeId,
        result: &AsyncResult,
        value: ValueId,
        arms: Vec<(TypeId, Thenable)>,
        origin: &Origin,
    ) -> Result<(), Diagnostic> {
        // A class reference can still be absent. Preserve its tag on that path.
        let erased = self.erased_from(value, id, origin);
        let join = self.new_block();
        let plain = self.new_block();
        for (class, arm) in arms {
            let test = self.push(
                OpKind::InstanceOf {
                    value: erased,
                    classes: self.classes_under(class),
                    test: ClassTest::Class,
                },
                HirType::Bool,
                origin.clone(),
            );
            let (hit, miss) = self.split_on(test);
            self.switch_to(hit);
            match arm {
                Thenable::Refused(reason) => {
                    let what = self.push(
                        OpKind::ConstString(format!("resolving a promise with {reason}").into()),
                        HirType::Managed(ManagedType::String),
                        origin.clone(),
                    );
                    self.runtime_call("nts_refused", vec![what], HirType::Void, origin.clone());
                    self.terminate(Terminator::Unreachable);
                }
                _ => {
                    let object = self.push(
                        OpKind::unerase(erased),
                        HirType::Managed(ManagedType::Object(class)),
                        origin.clone(),
                    );
                    let done = self.resolve_class_then(
                        id,
                        result.promise,
                        object,
                        (class, arm),
                        [join, plain],
                    )?;
                    self.jump_to(done);
                }
            }
            self.switch_to(miss);
        }
        self.jump_to(plain);
        self.switch_to(plain);
        // The fallthrough represents the original value, even if it is absent
        // and the declared promise payload was chosen from what `then` delivers.
        let promise = self.erased(result.promise, Absent::Impossible, origin);
        let promise = self.push(OpKind::unerase(promise), erased_promise(), origin.clone());
        self.runtime_call(
            "nts_promise_resolve_value",
            vec![promise, erased],
            HirType::Void,
            origin.clone(),
        );
        self.jump_to(join);
        self.switch_to(join);
        Ok(())
    }

    fn resolve_class_then(
        &mut self,
        at: NodeId,
        promise: ValueId,
        object: ValueId,
        (class, action): (TypeId, Thenable),
        [join, plain]: [BlockId; 2],
    ) -> Result<BlockId, Diagnostic> {
        let origin = self.origin(at);
        let (job, callable) = match action {
            Thenable::Job(job) => (job, None),
            Thenable::Getter {
                declaration,
                raises,
                job,
            } => {
                let suffix = if raises { RAISING_SUFFIX } else { "" };
                let callee = self
                    .accessor_callee_with_suffix(
                        declaration,
                        class,
                        &"then".into(),
                        MethodAccessor::Get,
                        suffix,
                    )?
                    .ok_or_else(|| self.unsupported(at, "a thenable with no `then` getter"))?;
                let returns = self.return_type_of(declaration)?;
                let get = |this: &mut Self| {
                    Ok(this.push(
                        OpKind::Call {
                            callee,
                            args: vec![object],
                            frame: None,
                        },
                        returns,
                        origin.clone(),
                    ))
                };
                let callable = if raises {
                    self.reject_raised(at, promise, None, join, get)?
                } else {
                    get(self)?
                };
                let Some(job) = job else { return Ok(plain) };
                (job, Some(callable))
            }
            Thenable::Refused(_) => unreachable!("handled by the class dispatch"),
        };
        self.queue_thenable_job(at, job, object, promise, callable, &origin)?;
        Ok(join)
    }

    /// Refuse where a thenable would resolve this promise with something its
    /// payload cannot hold.
    ///
    /// The payload is the checker's, and the checker reads `then` from the
    /// *static* type: `await held` with `held: Base` is typed `Base`, and a
    /// `Derived` that declares `then(onFulfilled: (value: number) => ...)`
    /// resolves it with a number. Node answers the number. Here the slot is a
    /// `Base` pointer, so the honest answer is to say so rather than to read a
    /// number's bits as one.
    ///
    /// What `then` delivers is its first callback's first parameter, which is
    /// the resolving function's signature. An erased payload holds anything,
    /// and two references share a reader; anything else must be the same
    /// representation.
    fn check_delivery(&self, id: NodeId, job: usize, payload: &HirType) -> Result<(), Diagnostic> {
        let ClosureSource::Job {
            resolve: Some(resolve),
            ..
        } = self.closures[job].source
        else {
            // A `then` with no `onFulfilled` never fulfils anything.
            return Ok(());
        };
        let delivered = self.closures[resolve]
            .signature_type(self.snapshot)
            .and_then(|ty| signature_key(self.snapshot, ty))
            .and_then(|(parameters, _)| parameters.first().copied())
            .and_then(|ty| self.represent(ty))
            .map(in_a_slot);
        let Some(delivered) = delivered else {
            return Ok(());
        };
        // A thenable delivered is resolved in turn, through its own job, so
        // what finally arrives is decided there -- and the reader at the
        // `await` asks its tag, which is where a mismatch then says so.
        if !self.thenable_candidates(&delivered).is_empty() {
            return Ok(());
        }
        // The resolving function settles at what it delivers, so the reader
        // here must read that: the same type, a reference beside a reference,
        // or an erased payload's tag -- except a native handle, which a
        // promise of one holds boxed and an erased reader would hand back as
        // the box.
        // A `void` payload is read by nothing, so anything may arrive in it.
        let holds = match (payload, &delivered) {
            (HirType::Void, _) => true,
            (_, HirType::NativePointer(_)) => payload == &delivered,
            (HirType::Erased, _) | (HirType::Managed(_), HirType::Managed(_)) => true,
            (payload, delivered) => payload == delivered,
        };
        if holds {
            return Ok(());
        }
        Err(self.unsupported(
            id,
            &format!(
                "resolving a promise typed to settle with {payload:?} through a thenable whose `then` delivers \
                 {delivered:?}, which the checker typed from a class above the one declaring `then`",
            ),
        ))
    }

    /// The thenable classes a value of this type can be an instance of, most
    /// derived first: those below it, and the one above it that declares
    /// `then` if it inherits one. Everything, for an erased value.
    pub(super) fn thenable_candidates(&self, ty: &HirType) -> Vec<TypeId> {
        let related = |class: &TypeId, to: TypeId| {
            self.hierarchy.descends_from(*class, to) || self.hierarchy.descends_from(to, *class)
        };
        let mut found: Vec<TypeId> = match ty {
            HirType::Erased => self.thenables.classes.keys().copied().collect(),
            HirType::Managed(ManagedType::Object(declared))
                if declared.0 < crate::hir::SYNTHETIC_TYPE_FLOOR =>
            {
                self.thenables
                    .classes
                    .keys()
                    .copied()
                    .filter(|class| related(class, *declared))
                    .collect()
            }
            _ => Vec::new(),
        };
        let depth = |class: TypeId| self.hierarchy.ancestors(class).count();
        found.sort_by_key(|class| (std::cmp::Reverse(depth(*class)), class.0));
        found
    }

    /// The job for a binding's `then`, where the value a resolve site
    /// resolves with has one in its checker type -- or the site's refusal,
    /// where the census could not make one.
    ///
    /// Static, because the type is all there is to ask: see `Then::Function`.
    /// So it is a proof, as a class at or above the static type is, and every
    /// answer that is not a plain job refuses here.
    pub(super) fn binding_thenable(&self, id: NodeId) -> Result<Option<usize>, Diagnostic> {
        if self.thenables.signatures.is_empty() {
            return Ok(None);
        }
        let Some(ty) = self
            .resolved_node(id)
            .and_then(|node| self.snapshot.node_types.get(&node).copied())
        else {
            return Ok(None);
        };
        let found = binding_thens::collect(self.snapshot, &self.thenables, ty)
            .map_err(|reason| self.unsupported(id, reason))?;
        let signature = match found {
            binding_thens::Found::None => return Ok(None),
            binding_thens::Found::One(signature, true) => signature,
            // A union that holds one: `IAsyncOperation<T> | null` is either
            // the operation or not, and which is a run-time question the
            // static choice cannot ask.
            _ => {
                return Err(self.unsupported(
                    id,
                    "resolving a promise with a value that may or may not be a binding's thenable, which is chosen \
                     from the type rather than tested for",
                ));
            }
        };
        match self.thenables.signatures.get(&signature) {
            Some(Thenable::Job(job)) => Ok(Some(*job)),
            Some(Thenable::Refused(reason)) => {
                Err(self.unsupported(id, &format!("resolving a promise with {reason}")))
            }
            Some(Thenable::Getter { .. }) | None => Ok(None),
        }
    }

    /// The node whose value a resolve site resolves with: what an `await`
    /// awaits and a `return` returns, the argument of `resolve(x)` or
    /// `Promise.resolve(x)`, and otherwise the site itself -- a concise
    /// `async` arrow's body is both.
    fn resolved_node(&self, id: NodeId) -> Option<NodeId> {
        match self.kind_of(id) {
            Some(syntax::AWAIT_EXPRESSION | syntax::RETURN_STATEMENT) => {
                self.children(id).first().copied()
            }
            _ if self.call_site(id).is_some() => self.arguments_of(id).first().copied(),
            _ => Some(id),
        }
    }

    /// Queue `NewPromiseResolveThenableJob` for `thenable`, to resolve
    /// `promise`: `HostEnqueuePromiseJob`, with the job the census made for its
    /// class.
    fn queue_thenable_job(
        &mut self,
        id: NodeId,
        job: usize,
        thenable: ValueId,
        promise: ValueId,
        callable: Option<ValueId>,
        origin: &Origin,
    ) -> Result<(), Diagnostic> {
        let thenable_ty = self.thenable_type(job)?;
        let thenable = self.coerce(thenable, &thenable_ty, id)?;
        // See `erased_promise`: the job holds the promise without its payload.
        let erased = self.erased(promise, Absent::Impossible, origin);
        let promise = self.push(OpKind::unerase(erased), erased_promise(), origin.clone());
        let object = self.allocate(
            HirType::Managed(ManagedType::Object(closure_type(job))),
            origin,
        );
        self.field_set(object, 0, thenable, origin);
        self.field_set(object, 1, promise, origin);
        if let Some(callable) = callable {
            self.field_set(object, 2, callable, origin);
        }
        let layout = self.thenable_job_layout(job, thenable_ty)?;
        self.layouts.push(layout);
        self.used_closures.push(job);
        // Present whenever a class declares `then`, which is a superset of
        // there being a job -- see where the hierarchy numbers it.
        let Some(slot) = self.hierarchy.closure_slot else {
            return Err(self.unsupported(id, "a thenable job in a program with no closure slot"));
        };
        let slot = self.push(OpKind::DispatchSlot(slot), HirType::NUMBER, origin.clone());
        self.runtime_call(
            "nts_enqueue_job",
            vec![object, slot],
            HirType::Void,
            origin.clone(),
        );
        Ok(())
    }

    /// Settle an `async` function's promise and hand it back.
    ///
    /// The function's HIR return type is the promise, not the payload, so every
    /// `return` in the body becomes two steps: settle, then return the promise
    /// that was allocated on entry.
    ///
    /// Which `fulfill` depends on the payload's representation, which is the
    /// whole reason [`ManagedType::Promise`] carries one. The runtime stores a
    /// tagged union and the tag has to be right: a number written into the
    /// reference slot is a pointer the collector would follow.
    pub(super) fn settle_and_return(
        &mut self,
        id: NodeId,
        result: &AsyncResult,
        value: Option<ValueId>,
    ) -> Result<(), Diagnostic> {
        self.settle(id, result, value)?;
        self.terminate(Terminator::Return(Some(result.promise)));
        Ok(())
    }
}
