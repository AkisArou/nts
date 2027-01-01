//! Select the raising entry or refuse an uncarryable call, and emit the raised-result test.

use super::method_calls::MethodRaisingDispatch;
use super::raising_reachability::CalleeOrigin;
use super::{
    A_FUNCTION_WRITTEN_AS_A_VALUE, BinOp, BlockId, Callee, Diagnostic, Edge, Exit, Func,
    FuncBuilder, HirType, MemberKey, NodeId, OpKind, Origin, RAISING_SUFFIX,
    THROUGH_A_FUNCTION_VALUE, Terminator, TypeId, TypeKind, ValueId, a_callee_with_a_body,
    a_copy_can_be_made_of, a_method_under_a_computed_key, a_value_held_call, a_value_held_callee,
    access_families, an_inlined_construction, calls_in_the_body_of, children_in_the_body_of,
    children_that_run, erased_calls, interface_family_can_raise, interface_member_of,
    is_generic_function, planned_callee, raising_callees_of, syntax,
};

/// Read the raised successor of the placed test emitted by
/// [`FuncBuilder::emit_the_raise_test`]. The poll must immediately follow
/// this call, and only the zero comparison may intervene before the branch.
pub(in crate::hir) fn raise_test<'a>(
    func: &Func,
    tail: &[ValueId],
    terminator: &'a Terminator,
) -> Option<(BlockId, &'a [ValueId])> {
    let [call, flag, rest @ ..] = tail else {
        return None;
    };
    let Terminator::Branch {
        cond,
        then_target,
        then_args,
        ..
    } = terminator
    else {
        return None;
    };
    let OpKind::Binary {
        op: BinOp::Ne,
        lhs,
        rhs,
    } = func.value(*cond).kind
    else {
        return None;
    };
    (matches!(func.value(*call).kind, OpKind::Call { .. })
        && matches!(&func.value(*flag).kind,
            OpKind::Call { callee: Callee::External(name), args, frame: None }
                if name == "nts_raising" && args.is_empty())
        && lhs == *flag
        && matches!(func.value(rhs).kind, OpKind::ConstInt(0))
        && (rest == [rhs, *cond] || rest == [*cond]))
    .then_some((*then_target, then_args.as_slice()))
}

#[cfg(test)]
#[test]
fn raising_test_recognizes_the_emitted_successor() {
    use super::LoweringSnapshot;
    use nts_diagnostics::{Location, SourceId, Span};
    use nts_semantic_schema::SemanticSnapshot;

    let snapshot = SemanticSnapshot::default();
    let lowering = LoweringSnapshot::new(&snapshot);
    let mut builder = FuncBuilder::probe(&lowering);
    let origin = Origin::source(Location {
        file: SourceId(0),
        span: Span::new(0, 1),
    });
    builder.runtime_call("example", Vec::new(), HirType::Void, origin.clone());
    builder.emit_the_raise_test(&origin);
    let normal = builder.current;
    builder.terminate(Terminator::Unreachable);
    let function = builder.finish(
        "example".to_owned(),
        Vec::new(),
        HirType::Void,
        origin,
        false,
    );
    let entry = &function.blocks[0];
    let Some((raised, [])) = raise_test(&function, &entry.ops, &entry.terminator) else {
        panic!("lowering's test must identify the raised successor");
    };
    assert_ne!(raised, normal);
    assert_eq!(
        function.blocks[raised.0 as usize].terminator,
        Terminator::Return(None)
    );
}

/// How one instantiated receiver supplies the member a generic body invokes.
/// A stored callable uses the closure entry, rather than a named method copy.
/// Unresolved retains an uncallable argument; ordinary member lowering supplies
/// its diagnostic, without inventing a callee or throwing edge here.
pub(super) enum ArgumentMembers {
    Named(Vec<NodeId>),
    Stored(Option<u32>),
    Unresolved,
}

impl FuncBuilder<'_> {
    /// The first call anywhere inside `node`, if there is one.
    ///
    /// Returns the *call* rather than a bool so the refusal can point at it: a
    /// diagnostic on the `try` sends a reader looking at the wrong line, and
    /// the whole point of the refusal is which call it is.
    ///
    /// A `new` counts. It runs a constructor, and a constructor throws as
    /// readily as anything else -- `new ERR_INVALID_ARG_TYPE(...)` is how this
    /// corpus raises most of its errors.
    ///
    /// Only a call into code **this program compiles**, which is the difference
    /// between a refusal and a regression. `try { throw new RangeError(m) }
    /// catch { }` is the commonest shape there is and it *works*: the throw and
    /// the handler are in one function, and a provided error's constructor is
    /// emitted inline by this compiler and cannot throw. A runtime helper
    /// cannot either -- it aborts where it refuses, which is not a `throw` and
    /// reaches no handler by design. Refusing those would have cost the working
    /// half to fix the broken one.
    pub(super) fn call_within(
        &self,
        node: NodeId,
        handled: &mut Vec<NodeId>,
    ) -> Option<(NodeId, String)> {
        self.check_call_within(node, handled, &mut None)
    }

    pub(super) fn check_call_within(
        &self,
        node: NodeId,
        handled: &mut Vec<NodeId>,
        deferred: &mut Option<&mut Vec<(NodeId, String)>>,
    ) -> Option<(NodeId, String)> {
        // **A `new` of a class with no constructor of its own runs its chain's field
        // initializers inline, in this `try`** ([`an_inlined_construction`]), so this
        // `try` handles their calls as its own: after the arguments and, where a base
        // declares one, the inherited constructor, which is the call the `new` is.
        // With no constructor anywhere there is no callee to name a copy of, and
        // nothing to refuse for want of one.
        let Some(construction) = an_inlined_construction(self, node) else {
            return self.call_within_one(node, handled, deferred);
        };
        let initializers = construction
            .chain
            .into_iter()
            .rev()
            .flat_map(|class| children_in_the_body_of(self, class));
        if construction.constructor.is_none() {
            return children_that_run(self, node)
                .into_iter()
                .chain(initializers)
                .find_map(|child| self.check_call_within(child, handled, deferred));
        }
        let initializers: Vec<NodeId> = initializers.collect();
        self.call_within_one(node, handled, deferred).or_else(|| {
            initializers
                .into_iter()
                .find_map(|child| self.check_call_within(child, handled, deferred))
        })
    }

    /// [`Self::call_within`] for one node, with what it runs below it.
    fn call_within_one(
        &self,
        node: NodeId,
        handled: &mut Vec<NodeId>,
        deferred: &mut Option<&mut Vec<(NodeId, String)>>,
    ) -> Option<(NodeId, String)> {
        let implicit = self.implicit_iterator_callees(node);
        if !implicit.is_empty() {
            if self
                .required_iterator_callees(node)
                .iter()
                .any(|declaration| !self.raising.contains(declaration))
            {
                return Some((
                    node,
                    "an implicit iterator call whose raising entry is unavailable".to_owned(),
                ));
            }
            handled.push(node);
        }
        if !self.printers.at(node).is_empty() || self.calls_empty_callback(node) {
            return self.check_child_calls(node, handled, deferred);
        }
        if self.invocation(node).is_some() && self.calls_compiled_code(node) {
            // The statement probe already assigned this check to an inner
            // source handler. The lazy module's rejection edge is outside it.
            if !self.catch.module_raising_sites.is_empty()
                && self
                    .catch
                    .module_raising_sites
                    .contains(&self.location(node))
            {
                return self.check_child_calls(node, handled, deferred);
            }
            // **Unless a raising copy of the callee exists**, in which case
            // this call names it and is followed by a test -- which is the
            // handler edge the refusal below exists for the absence of. The
            // same walk decides both so that the set of calls this `try`
            // handles and the set it refuses cannot drift apart.
            //
            // **And then the children that run before it**, whichever arm handles
            // it: the receiver and the arguments are evaluated before the call, so
            // a `throw` in `outer(argument(n))`'s `argument` reaches this handler
            // too -- and returning here left `argument` unexamined and unnamed, so
            // its `throw` ended the program where node catches.
            if self.has_a_raising_copy(node) {
                handled.push(node);
                return self.check_child_calls(node, handled, deferred);
            }
            // **Or the raising uniform entry**, which is the same handler edge
            // through a slot instead of through a name. A raising copy is made of
            // plain functions and a closure's body is not one, so a call reaching
            // one through a function value had nothing to name -- the largest
            // refused shape either test262 corpus has, 548 cases whose only root
            // is this sentence.
            //
            // Decided here rather than at the call, so that the set of calls this
            // `try` handles and the set it refuses are still one answer: the
            // dispatch below reads `raising_calls`, and a site that decided for
            // itself could name the raising slot in a `try` this walk had refused.
            //
            // The slot is the whole condition. `declare_raising_entries` fills it
            // on every layout that fills the ordinary one, so a program that has
            // it has an entry for every callable class -- and a program without it
            // has no closures at all, where the call refuses anyway.
            if self.calls_a_closure(node) {
                if self.hierarchy.raising_call_slot.is_some() && self.hierarchy.closures_carry {
                    handled.push(node);
                    return self.check_child_calls(node, handled, deferred);
                }
                // **A fifth answer, and it names a fifth piece of work.** The entry
                // exists and this program may not dispatch at it, because some body
                // it would lower with `raises` set cannot carry what *it* calls --
                // the holder `what_holds_the_gate_off` names. Its own sentence
                // rather than the one above, because the
                // two are cleared by different work and a census matching on text
                // has to pick one. See `what_holds_the_gate_off` for why the
                // question is asked of the whole program.
                let holder = self
                    .hierarchy
                    .gate_holder
                    .as_deref()
                    .unwrap_or("some closure in this program calls something whose own `throw` cannot be carried");
                return Some((node, format!("through a closure, and {holder}")));
            }
            let why = self.why_no_raising_copy(node);
            if self.call_site(node).is_some()
                && self.is_in_catch(self.location(node))
                && let Some(sites) = deferred.as_mut()
            {
                sites.push((node, why));
                return self.check_child_calls(node, handled, deferred);
            }
            return Some((node, why));
        }
        // **An accessor is a call**, which is the first sentence of
        // `tests/programs/accessors` and was not true of this guard: it matched
        // `CallExpression` and `NewExpression`, and a getter read is a
        // `PropertyAccessExpression`. So `try { return c.checked } catch { }`
        // compiled, and the throw crossed the boundary the refusal exists to
        // name -- **6 of 29 cases declined** where node answers `-1`, on a
        // program the compiler reported as complete. A setter does it too:
        // `try { c.checked = n } catch { }` is the same call under an
        // assignment.
        //
        // It reads as a property everywhere except where it matters, which is
        // exactly what the accessors example warns about one level down --
        // "laying `doubled` out as a field and emitting a load for `b.doubled`
        // would read whatever happens to sit at that offset". The guard made
        // the same mistake about control flow rather than about storage.
        let direct_accessors = self.super_accessor_declarations(node);
        if !direct_accessors.is_empty() {
            for declaration in direct_accessors
                .into_iter()
                .filter(|declaration| self.super_accessor_can_raise(*declaration, self.throwing))
            {
                if !self.raising.contains(&declaration) {
                    return Some((node, self.missing_super_accessor_copy(declaration)));
                }
                handled.push(node);
            }
            return self.check_child_calls(node, handled, deferred);
        }
        if let Some(symbols) = self.accessor_symbols_run_by(node) {
            // **An accessor that cannot raise is nothing for this `try` to do**, and it
            // is not pushed: nothing to name and nothing to test, which is the same
            // answer `calls_compiled_code` gives a pure call in the arm above. Without
            // it `return box.plain` was refused beside the throwing getter, because a
            // quiet accessor is in no `copyable` set and so has no copy to find.
            if !self.an_accessor_that_can_raise(&symbols) {
                return self.check_child_calls(node, handled, deferred);
            }
            // **Handled where the accessor has a copy**, which it can now:
            // `lower_class` builds one for a `get` or a `set` as it does for a method,
            // `accessor_callee` names it, and the flag test follows the call. Decided
            // here for the reason the call arm above gives -- this walk fills
            // `raising_calls` and the site reads it, so a site cannot name a copy
            // inside a `try` this walk refused.
            if self.has_a_raising_copy(node) {
                handled.push(node);
                return self.check_child_calls(node, handled, deferred);
            }
            return Some((node, "an accessor, which is a call".to_owned()));
        }
        // **So is a comparator**, where every other array callback is not:
        // `map`'s is lowered into the loop, so its `throw` is this function's
        // and reaches the handler; `sort` *calls* its comparator
        // (`lower_sort_with`), so a `throw` in it crosses a call like any other.
        if self.sorts_with_a_comparator(node) {
            // **A closure call in all but spelling, and it takes the same answer.**
            // `lower_sort_with` dispatches the comparator at the uniform raising entry
            // through `call_a_closure_entry`, which carries a `throw` exactly as a call
            // through a function value does -- so the condition is the slot's, as it is
            // for `calls_a_closure` above, and for the same reason: this walk decides,
            // and the site reads `raising_calls`.
            if self.hierarchy.raising_call_slot.is_some() && self.hierarchy.closures_carry {
                handled.push(node);
                return self.check_child_calls(node, handled, deferred);
            }
            return Some((node, "a `sort` comparator, which is called".to_owned()));
        }
        // Not into a nested function: a closure written inside a `try` is not
        // *called* by it, and refusing on one would refuse every `try` holding
        // a callback that runs somewhere else entirely.
        if matches!(
            self.kind_of(node),
            Some(
                syntax::FUNCTION_DECLARATION | syntax::FUNCTION_EXPRESSION | syntax::ARROW_FUNCTION
            )
        ) {
            return None;
        }
        // **`children_that_run`, because a `try` whose dead branch is inline was
        // still refused.** `f7c244445` gave the two *analyses* this treatment and
        // left the walk that refuses the `try` itself reading every child -- so a
        // dead branch in a **callee** cleared and a dead branch in the `try`'s own
        // body did not. The React lane measured the difference: 49 `try`s in
        // `ReactFiberCommitEffects.ts` write `try { … if (isDevelopment) { destroy =
        // runWithFiberInDEV(…) } … }` **inline**, which is the shape my fixture did
        // not have, and every one stayed refused.
        self.check_child_calls(node, handled, deferred)
    }

    fn check_child_calls(
        &self,
        node: NodeId,
        handled: &mut Vec<NodeId>,
        deferred: &mut Option<&mut Vec<(NodeId, String)>>,
    ) -> Option<(NodeId, String)> {
        children_that_run(self, node)
            .into_iter()
            .find_map(|child| self.check_call_within(child, handled, deferred))
    }

    /// Whether `node` is `xs.sort(compare)` or `xs.toSorted(compare)` on an
    /// array or a typed array: the calls [`Self::lower_sort_with`] makes into the comparator.
    fn sorts_with_a_comparator(&self, node: NodeId) -> bool {
        let Some(site) = self.call_site(node) else {
            return false;
        };
        if site.arguments(self).is_empty() {
            return false;
        }
        let callee = site.callee;
        if self.kind_of(callee) != Some(syntax::PROPERTY_ACCESS_EXPRESSION) {
            return false;
        }
        let children = self.children(callee);
        let named = children
            .last()
            .and_then(|member| self.literal_name(*member))
            .is_some_and(|name| name == "sort" || name == "toSorted");
        let on_an_array = children
            .first()
            .and_then(|receiver| self.snapshot.node_types.get(receiver))
            .is_some_and(|ty| {
                matches!(
                    self.snapshot
                        .types
                        .get(ty.0 as usize)
                        .map(|record| &record.kind),
                    Some(TypeKind::Array(_) | TypeKind::Tuple(_))
                )
            });
        named && (on_an_array || self.view_method_can_raise(node))
    }

    /// Why this call has no raising copy, in the words that name the repair.
    ///
    /// **The refusal used to say only that a throw would not reach the handler**,
    /// which is a fact about the `try` and not about what is missing. The React
    /// lane derived the distinction below by reading their own source for 14
    /// blockers -- ten closures, one method, three both -- work the message
    /// should have done, and which a census cannot do at all.
    ///
    /// The four answers are four different pieces of work, and that is the point
    /// of separating them: a closure needs a raising variant reachable through a
    /// dispatch slot, a method needs `raising_copies` to cover more than
    /// `FUNCTION_DECLARATION`, and a plain function that lost the fixpoint needs
    /// whatever *it* calls fixed first. The sentences are deliberately not
    /// prefixes of one another, so a census matching on text has to pick one.
    fn why_no_raising_copy(&self, call: NodeId) -> String {
        match self.reason_without_a_leaf(call) {
            Some(local) => local.to_owned(),
            // A plain function that was eligible and lost the fixpoint: it calls
            // something that can raise and cannot be copied. The repair is that
            // callee's, not this call's, which is why the sentence points down
            // -- and names what it points at.
            //
            // **The leaf is the whole value of this arm.** Without it the React
            // lane had 12 of 14 blockers saying "something further down", which
            // is the sentence they had already derived by reading source. With
            // it, a census classifies itself.
            None => match self
                .snapshot
                .call_targets
                .get(&call)
                .and_then(|target| target.callee)
                .and_then(|declaration| {
                    let mut seen = rustc_hash::FxHashSet::default();
                    self.the_leaf_that_cannot_be_carried(declaration, 0, &mut seen)
                }) {
                Some((name, why)) => format!(
                    "a function that itself calls something whose `throw` cannot be carried: \
                     `{name}`, {why}"
                ),
                None => "a function that itself calls something whose `throw` cannot be carried"
                    .to_owned(),
            },
        }
    }

    /// Why this call has no raising copy, **without looking down the chain**.
    ///
    /// `None` is the transitive case: a plain function that was eligible and lost
    /// the fixpoint. Split out because the leaf walk has to ask this question of
    /// every call it passes, and asking [`Self::why_no_raising_copy`] instead is
    /// mutual recursion with the bound on the wrong edge -- which is exactly what
    /// it was, and it overflowed the stack on the React lane's reconciler at
    /// about 38,760 frames. The depth counter was incremented on the walk's own
    /// recursive call and reset to zero every time the sentence was rebuilt, so
    /// a cyclic call graph -- `commitRoot` and `flushPendingEffects` call each
    /// other -- never reached the limit.
    ///
    /// A bound has to sit on every edge of the cycle it bounds, and the cheapest
    /// way to be sure of that is for the walk to have one entry point.
    /// Whether this call's callee is a **closure object** at run time, however the
    /// checker resolved it: a value it has no body for, or an arrow or function
    /// expression it does.
    ///
    /// **The distinction the two sentences draw does not survive here**, and that is
    /// the point. `(() => { … })()` and `try { held() }` have a body the checker can
    /// name, and `fn()` on a parameter does not -- but every one of them is a closure
    /// when it runs, and a closure has an entry at
    /// [`Hierarchy::raising_call_slot`](super::Hierarchy::raising_call_slot). So a raising body can carry all three, which
    /// is what an **IIFE inside a `try`** needed: the conformance lane counts 48
    /// test262 files whose gate nothing else holds down.
    /// **By value, and `std::ptr::eq` here made the compiler's answer depend on the
    /// build profile.** A `const` `&'static str` is inlined at each use, and whether
    /// the duplicates are merged into one address is the linker's business: the
    /// release profile (`lto = "thin"`, `codegen-units = 1`) merges them and the dev
    /// profile does not. So this read `true` under `cargo build --release` and
    /// `false` under `cargo test`, and `tests/programs/an-iife-inside-a-try` compiled for
    /// the gate and refused three of its arms for its own unit test -- one program,
    /// two answers, decided by a flag in `Cargo.toml`.
    ///
    /// Found by adding an IIFE arm to a second example and watching the test
    /// contradict `nts hir` on the same file; the two sets the gate is built from
    /// were identical in both profiles, which is what localised it here.
    ///
    /// A comparison of two distinct string constants, which is what this is, cannot
    /// have the same problem -- and the constants stay the single source of the
    /// sentence, which is the reason they exist.
    fn calls_a_closure(&self, call: NodeId) -> bool {
        if self.calls_intrinsic_callback(call) {
            return true;
        }
        // A constructor reached by `super()` never dispatches at a closure
        // slot, even if the checker supplied no declaration for the call.
        !erased_calls::inline_method(self, call)
            && self
                .call_site(call)
                .is_some_and(|site| self.kind_of(site.callee) != Some(syntax::SUPER_KEYWORD))
            && self.reason_without_a_leaf(call).is_some_and(|why| {
                why == THROUGH_A_FUNCTION_VALUE || why == A_FUNCTION_WRITTEN_AS_A_VALUE
            })
    }

    pub(super) fn reason_without_a_leaf(&self, call: NodeId) -> Option<&'static str> {
        // **A callee held in a value has a declaration and it is not a body.** The
        // checker resolves `fn()` where `fn: () => void` to that *type*'s
        // signature, whose declaration is the function-type annotation -- a node
        // no arm below matches, so the sentence fell through to the transitive
        // one and said "something whose `throw` cannot be carried" with no leaf
        // to name. Asked of the callee expression instead, which is where the
        // fact is: a name declaring a value is a value, whatever the checker
        // found for its type. See `calls_compiled_code`, which draws the same
        // line for the same reason.
        //
        // **A parameter was the only kind this asked about, and that was the
        // escape.** `const f = this.cb; f(n)` is the same fact about the same
        // call -- a function arrives at run time and no walk can say which -- and
        // because this said no, `calls_a_closure` said no, so
        // `dispatches_to_a_raising_entry` left the call at the *ordinary* uniform
        // entry inside a raising copy and the `throw` ended the program: 8 of 29
        // cases where node answers `-1`. One predicate for it now
        // ([`a_value_held_callee`]) with four readers, rather than one kind named
        // here and the rest left to a lookup that cannot see them.
        //
        // **And asked through [`a_value_held_call`]**, which looks through a cast and
        // reads an element as a value. This asked the callee's own symbol, so a `try`
        // directly around `queue[i]!()` fell to the checker's target -- the
        // function-type annotation, which no arm matches -- and was refused as
        // "neither a plain function nor a method" while the gate, asking the shared
        // predicate, carried the same call.
        if a_value_held_call(self.snapshot, self, call) {
            return Some(THROUGH_A_FUNCTION_VALUE);
        }
        let Some(declaration) = self
            .snapshot
            .call_targets
            .get(&call)
            .and_then(|target| target.callee)
        else {
            // No declaration to copy: the callee arrived as a value. Every
            // component and every effect in a React render is one of these.
            return Some(THROUGH_A_FUNCTION_VALUE);
        };
        match self.kind_of(declaration) {
            // **No arm for a `MethodDeclaration` any more.** It said "a method, and a
            // raising copy is made of plain functions only", which `eb92ee8f9` made
            // false: a method is copied. What is left when a method has no copy is
            // that it *lost the fixpoint*, which is its callee's reason and not the
            // method's -- so `None`, and the walk below names the leaf, exactly as it
            // does for a plain function. Keeping the arm described 746 occurrences
            // with a sentence about a limitation that no longer exists, and pointed
            // every reader at the wrong piece of work.
            // **And no arm for a `Constructor` any more either**, for the reason the
            // paragraph above gives about a method -- one construct over and a week
            // later. A `new` names `{owner}#constructor` directly, so its raising copy
            // is reached by naming it, and what is left when a constructor has no copy
            // is that it *lost the fixpoint*: its callee's reason, which the walk below
            // names. The old sentence described a limitation that never existed in the
            // form it claimed, and it stood at 21 occurrences in `stream`, 35 in `fs`,
            // 21 in `web-platform` and 14 in `assert`, pointing every reader at a
            // "`new` has no name to suffix" problem that `lower_new` disproves on the
            // line that spells the name.
            Some(syntax::GET_ACCESSOR | syntax::SET_ACCESSOR) => {
                Some("an accessor, and a raising copy is made of plain functions only")
            }
            Some(syntax::ARROW_FUNCTION | syntax::FUNCTION_EXPRESSION) => {
                Some(A_FUNCTION_WRITTEN_AS_A_VALUE)
            }
            // A plain function that was eligible and lost the fixpoint: the
            // repair is its callee's, not this call's. `None`, so the caller
            // walks down and names the leaf.
            _ => None,
        }
    }

    /// The call at the bottom of a transitive refusal, and why **it** cannot be
    /// carried.
    ///
    /// Walks down the declarations rather than up: each step asks the same
    /// question `call_within` asks of a `try`, so the leaf this names is the one
    /// a reader would find by following the chain by hand. The first
    /// non-transitive answer wins, which is the one that names a piece of work.
    ///
    /// **Bounded twice, and the two bounds do different jobs.** The visited set
    /// is what makes it terminate: a real call graph has cycles --
    /// `commitRoot` and `flushPendingEffects` call each other, and a scheduled
    /// closure reaches back to `performWorkOnRoot` -- and with it the recursion
    /// is bounded by the number of distinct functions. The depth is only about
    /// stack frames, so it is **sixty-four** and not eight: React's reconciler
    /// reaches its `try` through nine frames and a leaf below that, and at eight
    /// the walk gave up and named nothing on every one of its blockers. Sixty-four
    /// Rust frames is nothing against the 38,760 the unbounded version reached.
    ///
    /// The first version had the depth counter and overflowed the stack anyway,
    /// at about 38,760 frames on the React lane's reconciler: it asked
    /// `why_no_raising_copy` for each call, and that rebuilt the sentence by
    /// calling *back* into this walk with `depth` reset to zero. A bound has to
    /// sit on every edge of the cycle it bounds. Hence
    /// [`Self::reason_without_a_leaf`], which never recurses, and one entry
    /// point here.
    /// Why no copy can be made of this declaration, when none can.
    ///
    /// The three conditions `can_be_copied` tests, as sentences. It is a predicate
    /// and this is its prose, kept adjacent so a condition added there is a
    /// condition a reader here can see is missing.
    ///
    /// `None` where a copy *could* be made, which is the case where the leaf is
    /// further down and the walk should keep going.
    fn why_not_copyable(&self, declaration: NodeId) -> Option<&'static str> {
        // **The predicate first, and the sentences only as its prose.** The doc above
        // says a condition added to `a_copy_can_be_made_of` is one a reader here can
        // see is missing -- and when `eb92ee8f9` added the method, this still read
        // "which is not a plain function", so every method that merely lost the
        // fixpoint was described as a shape that is never copied. Asking the predicate
        // means a new kind falls through to the general sentence below instead of
        // being lied about.
        if a_copy_can_be_made_of(self.snapshot, self, declaration) {
            return None;
        }
        if is_generic_function(self.snapshot, declaration) {
            return Some(
                "a generic method inside a generic class or function, whose instances are not \
                 copied per instance of what encloses it",
            );
        }
        if self
            .node(declaration)
            .modifiers
            .contains(nts_semantic_schema::DeclarationModifiers::ASYNC)
        {
            return Some(
                "`async`, so its `throw` rejects the promise it returned rather than raising",
            );
        }
        // **An interface's member is not "neither": it is a method whose bodies belong to
        // somebody else.** The general sentence below described it as a shape that is
        // never copied, which is the mistake this function's own doc records `eb92ee8f9`
        // making about a method -- one kind further out. What is true is that the call
        // reaches the *implementors*, each of which is an ordinary method with an ordinary
        // copy, and that nothing offers those copies: `raising_copies` is seeded from the
        // callee the checker resolved, and for this call that is the body-less signature.
        //
        // `blockers/a-try-around-a-call-on-an-interface-typed-receiver` is the record, and
        // its header names the three things carrying it needs. Saying so here is the
        // difference between a refusal that names the work and one that denies it exists.
        if self.kind_of(declaration) == Some(syntax::METHOD_SIGNATURE) {
            return Some(
                "declared on an interface, so the bodies that would carry it belong to the \
                 implementors and nothing offers their copies",
            );
        }
        Some(
            "which is neither a plain function nor a method, and a raising copy is made of those only",
        )
    }

    fn the_leaf_that_cannot_be_carried(
        &self,
        declaration: NodeId,
        depth: u32,
        seen: &mut rustc_hash::FxHashSet<NodeId>,
    ) -> Option<(String, String)> {
        if depth >= 64 || !seen.insert(declaration) {
            return None;
        }
        // **This declaration itself, when nothing about its *calls* is the
        // problem.** A function that throws and cannot be copied is the leaf, and
        // until now the walk looked only at what it called -- so it fell through
        // to the loop, found every call carryable, and returned `None`. The caller
        // then printed "a function that itself calls something whose `throw`
        // cannot be carried" with nothing named, which is the sentence the React
        // lane had on **nine** `try`s in `ReactFiberCommitEffects.ts` and could not
        // bisect.
        //
        // Reproduced in eleven lines before this existed: a generic `boomGeneric<T>`
        // that throws, called through one plain function inside a `try`. Its
        // suffix is spoken for, so no copy is made, and no arm of
        // `reason_without_a_leaf` covers "not copyable" -- that function answers
        // for the *shape of the call*, and this is a fact about the callee.
        // No "does it throw" test, deliberately: every declaration this walk is
        // handed is the callee of a call `calls_compiled_code` already said can
        // raise -- the loop below guards on it, and so does the caller. So "no
        // copy can be made of it" is on its own the reason the chain stops here.
        if let Some(why) = self.why_not_copyable(declaration) {
            return Some((
                self.declared_name(declaration)
                    .unwrap_or_else(|| "the callee".to_owned()),
                why.to_owned(),
            ));
        }
        for call in calls_in_the_body_of(self, declaration) {
            // **The two shapes `a_copy_can_contain` refuses outright**, named here for
            // the same reason they are refused there: one rule, and now three readers.
            // `calls_compiled_code` answers *no* about `sort` -- it is a runtime
            // helper -- so the loop skipped straight past the one call in the body
            // that cannot be carried and the caller printed "something whose `throw`
            // cannot be carried" with nothing named, which is the sentence this walk
            // exists to replace.
            if self.sorts_with_a_comparator(call) {
                return Some((
                    self.spelled_callee(call),
                    "a `sort` comparator, which is called".to_owned(),
                ));
            }
            if self.reads_an_accessor(call) {
                return Some((
                    self.spelled_callee(call),
                    "an accessor, which is a call".to_owned(),
                ));
            }
            if self.has_a_raising_copy(call) || !self.calls_compiled_code(call) {
                continue;
            }
            match self.reason_without_a_leaf(call) {
                Some(why) => return Some((self.spelled_callee(call), why.to_owned())),
                // Transitive again: keep going down rather than naming a frame
                // the reader would have to walk through anyway.
                None => {
                    if let Some(next) = self
                        .snapshot
                        .call_targets
                        .get(&call)
                        .and_then(|target| target.callee)
                        && let Some(found) =
                            self.the_leaf_that_cannot_be_carried(next, depth + 1, seen)
                    {
                        return Some(found);
                    }
                }
            }
        }
        None
    }

    /// How a call's callee is written, for a diagnostic to name it by.
    ///
    /// `effect.create` rather than `create`, because the receiver is what tells
    /// a reader which call this is -- and a member's own text is all the node
    /// carries, so the two halves are read separately and joined.
    fn spelled_callee(&self, call: NodeId) -> String {
        let Some(site) = self.invocation(call) else {
            return "the call".to_owned();
        };
        let callee = site.callee;
        if let Some(text) = self
            .node(callee)
            .text
            .as_ref()
            .and_then(|text| text.as_utf8())
            .map(str::to_owned)
        {
            return text;
        }
        let parts = self.children(callee);
        match parts.as_slice() {
            [object, member] => {
                let object = self
                    .node(*object)
                    .text
                    .as_ref()
                    .and_then(|text| text.as_utf8())
                    .map_or_else(|| "_".to_owned(), str::to_owned);
                let member = self
                    .node(*member)
                    .text
                    .as_ref()
                    .and_then(|text| text.as_utf8())
                    .map_or_else(|| "_".to_owned(), str::to_owned);
                format!("{object}.{member}")
            }
            _ => "the call".to_owned(),
        }
    }

    /// Whether this call names a raising copy, as a suffix to append.
    ///
    /// Two sources, and they are the two halves of the invariant on
    /// [`Self::raises`]. A `try` registers the calls in its own body, which is
    /// what lets an ordinary function reach a copy at all. **And a raising copy
    /// names copies throughout its body**, guarded or not: a call it leaves
    /// plain would end the program from inside a `try` that compiled, which is
    /// the one outcome worse than the refusal this replaced.
    ///
    /// `Throwing::copyable` is what makes the second safe -- a copy exists for
    /// every raiser a copy can reach, by construction -- and
    /// `has_a_raising_copy` is still asked, because a callee that cannot raise
    /// has no copy and wants none.
    ///
    /// One function rather than a set the naming reads and the test reads
    /// again: the two answering differently is a call that names a copy and
    /// does not test, or tests and does not name one.
    pub(super) fn raising_suffix_of(&self, call: NodeId) -> &'static str {
        // **`has_a_raising_copy` on both sides, because a suffix is a *name*.**
        // `raising_calls` used to imply it -- `call_within` only put a call there
        // when a copy of its callee existed -- and no longer does: a call through a
        // function value is in that set and has no name to suffix. Asking the same
        // question in both branches keeps this answering "is there a copy called
        // this" rather than "is this call followed by a test", which is
        // [`Self::tested_for_a_raise`] and is now a wider set.
        let names_one =
            self.has_a_raising_copy(call) && (self.raising_calls.contains(&call) || self.raises);
        if names_one { RAISING_SUFFIX } else { "" }
    }

    /// Whether this call dispatches through [`Hierarchy::raising_call_slot`](super::Hierarchy::raising_call_slot)
    /// rather than through the ordinary uniform entry.
    ///
    /// Two ways in, and they are the two things a handler edge can come from:
    ///
    ///   the `try` around it   `lower_try` recorded the call in `raising_calls`
    ///                         before it lowered the body, so this and the walk
    ///                         that decided the `try` handles it are one answer.
    ///   this body raises      inside a raising copy every call that *can* raise
    ///                         names its raising form, because the copy's contract
    ///                         is to record and return rather than end the program
    ///                         -- see [`Self::raises`]. Without this arm a copy
    ///                         holding such a call would dispatch at the ordinary
    ///                         entry, which calls `nts_uncaught`, and the raise it
    ///                         exists to carry would end the program from inside a
    ///                         `try` that compiled.
    ///
    /// The second arm is what lets `a_copy_can_contain` admit an indirect callee at
    /// all, and those two are one decision: a copy may hold a call it cannot name
    /// exactly because this dispatches it at an entry that can.
    pub(super) fn dispatches_to_a_raising_entry(&self, call: NodeId) -> bool {
        self.hierarchy.raising_call_slot.is_some()
            && (self.raising_calls.contains(&call) || self.raises)
            && self.calls_a_closure(call)
    }

    /// Refuse a call a raising body cannot carry, which is the whole of what makes
    /// that body's contract true.
    ///
    /// A raising body records an uncaught `throw` and returns, and its caller tests
    /// the flag -- so a call inside it that can raise and is **not** followed by that
    /// test is a `throw` that ends the program from inside a `try` that compiled.
    ///
    /// **`raising_copies` guarantees this for a plain function and nothing guaranteed
    /// it for a closure.** `a_copy_can_contain` shrinks the eligible set until every
    /// callee of a copy can be carried; `lower_wanted_closures` builds a raising
    /// variant of every closure it builds, with no eligibility to lose. So a closure
    /// whose body called a **method** got a variant that called that method's plain
    /// entry, and `outcomes/a-throw-one-call-below-a-function-value` is the record --
    /// the conformance lane found it through test262's
    /// `classelementname-abrupt-completion`, one call deeper than any arm I had
    /// written. The differential cannot see it: an abort reads as "the compiled
    /// program declined".
    ///
    /// **Here rather than in `test_for_a_raise`, and that mattered.** The first
    /// version sat there and never fired, because a *method* call does not go through
    /// `push_call` at all -- six entries in the probe, every one from another path.
    /// `lower_call` is the single entry every `CallExpression` passes, so it sees what
    /// the push sites individually do not.
    ///
    /// The refusal becomes the abort entry: `lower_wanted_closures` turns an `Err`
    /// from the raising build into `refuses_to_cross`' shell, so a `try` reaching such
    /// a closure aborts by name instead of losing the `throw`. Measured at **0
    /// reachable entries** across all 29 runtime corpora.
    pub(super) fn a_raising_body_carries_this_call(&self, id: NodeId) -> Result<(), Diagnostic> {
        if !self.raises
            || self.iterators.generator_request(id)
            || self.intrinsic_constructor_check(id)
            || self.tested_for_a_raise(id)
            || erased_calls::inline_method(self, id)
            || self.calls_empty_callback(id)
        {
            return Ok(());
        }
        let construction = an_inlined_construction(self, id);
        // A constructor-free chain only runs its arguments and field
        // initializers. Their calls reach this check individually.
        if construction
            .as_ref()
            .is_some_and(|site| site.constructor.is_none())
        {
            return Ok(());
        }
        let owner = construction
            .and_then(|site| site.constructor)
            .filter(|constructor| self.has_a_body(*constructor))
            .and_then(|constructor| self.enclosing_class(constructor));
        let why = if let Some(owner) = owner {
            // A super site can be typed through a heritage alias. Look up the
            // class owning the actual authored body for the throwing bit and
            // the diagnostic.
            if self
                .hierarchy
                .declaration_symbol(owner)
                .is_some_and(|symbol| !self.throwing.contains(&symbol))
            {
                return Ok(());
            }
            self.class_name(owner).map_or_else(
                || self.why_no_raising_copy(id),
                |name| format!("`{name}#constructor` has no raising copy"),
            )
        } else {
            // **A call through a value is compiled code too, and `calls_compiled_code` is
            // keyed on the callee's declaration, which a value has none of.** So a copy
            // holding `const f = this.cb; f(n)` passed this check, dispatched at the
            // *ordinary* uniform entry and lost the `throw`: 8 of 29 cases ending the
            // program where node answers `-1`, pinned by
            // `blockers/a-callback-held-in-a-field-with-the-raising-gate-off`, whose
            // gate-on sibling in `tests/programs/` agrees with node instead.
            //
            // `a_copy_can_contain` predicts which bodies are safe to copy and this verifies
            // it at the body, which is the division that matters here: the prediction is
            // made before lowering and has to assume the raising uniform entry will take
            // every such call, and `dispatches_to_a_raising_entry` is what actually decides
            // that -- per call, with `calls_a_closure` as its third condition. Where the two
            // part company the answer must be a **refusal**, and only the verifier can give
            // one, because only it has the lowered call.
            if !self.calls_compiled_code(id) && !a_value_held_call(self.snapshot, self, id) {
                return Ok(());
            }
            self.why_no_raising_copy(id)
        };
        Err(self.unsupported(
            id,
            &format!(
                "a call inside a body that carries a `throw` back to its caller, whose own \
                 callee cannot carry one: {why}"
            ),
        ))
    }

    /// Whether this call is followed by the `nts_raising` test.
    ///
    /// The union of the two ways a callee can raise into this body: a *named*
    /// callee whose raising copy this call names ([`Self::raising_suffix_of`]), and
    /// a *value* dispatched at the raising uniform entry
    /// ([`Self::dispatches_to_a_raising_entry`]). One predicate, because the test
    /// and the dispatch disagreeing is a raise nobody looks for or a branch on a
    /// flag nobody sets.
    pub(super) fn tested_for_a_raise(&self, call: NodeId) -> bool {
        !self.raising_suffix_of(call).is_empty() || self.dispatches_to_a_raising_entry(call)
    }

    /// The source-call adapter for the member decision shared with emission.
    /// Captures and const aliases carry the specialization's receiver type.
    fn method_raising_at(&self, call: NodeId) -> Option<MethodRaisingDispatch> {
        let (receiver, member) = self.method_receiver_at(call)?;
        self.raising_method_dispatch(receiver, &member)
    }

    /// The receiver emission will use, including a structural copy's aliases.
    /// Slot seeding reads this same adapter before numbering dispatch families.
    pub(super) fn method_receiver_at(&self, call: NodeId) -> Option<(TypeId, MemberKey)> {
        let site = self.call_site(call)?;
        if site.rebound_static_declaration(self).is_some() {
            return None;
        }
        let member = site.method_member(self)?;
        let receiver = member.receiver;
        let key = self.access_key(member.access, "")?;
        let effective = self
            .node(receiver)
            .symbol
            .and_then(|symbol| self.retyped_symbols.get(&symbol.0))
            .cloned()
            .or_else(|| self.type_of(receiver));
        let HirType::Managed(super::ManagedType::Object(receiver)) = effective? else {
            return None;
        };
        Some((receiver, MemberKey::method(key)))
    }

    /// Whether this call's callee is a plain function with a raising copy.
    ///
    /// The call's *resolved* declaration, not the name at the site: an
    /// `import { validate }` puts a local symbol here and the copy is keyed by
    /// the declaration, which is what `raising_copies` collected and what the
    /// emitted name comes from.
    fn has_a_raising_copy(&self, call: NodeId) -> bool {
        // An inline conversion has implicit printer callees, but the builtin
        // itself has no suffixed entry to name. printer_text tests and throws
        // the callback's pending payload at the conversion boundary instead.
        if !self.printers.at(call).is_empty()
            || self.iterators.at(call).next().is_some()
            || self.iterators.steps_a_held_function(call)
        {
            return false;
        }
        if let Some(structural) = self.calls.structural
            && let Some((suffix, _)) = self.calls.structural(call)
            && planned_callee(self, call)
                .is_some_and(|callee| structural.raising.contains(&(callee, suffix.clone())))
        {
            return true;
        }
        if let Some(copied) = self.accessors_have_raising_copies(call) {
            return copied;
        }
        if let Some(dispatch) = self.method_raising_at(call) {
            return matches!(
                dispatch,
                MethodRaisingDispatch::Direct | MethodRaisingDispatch::Virtual(_)
            );
        }
        // Through [`raising_callees_of`], which is the one place that turns a site into
        // the declarations a copy belongs to: the set was built from the
        // implementation, and a call to an overloaded function resolves to a
        // *signature*, so asking with the resolved node named a copy nobody built.
        //
        // **All of them, which only matters for an accessor**: an access runs a `get`
        // or a `set` and the syntax does not say which, so a site may name a copy only
        // where both halves have one. Where only one does, this says no and
        // `a_copy_can_contain` says no with it -- one rule, so the name a site spells
        // and the carrying a copy is admitted on cannot disagree. For a call the list
        // is at most one and this is the sentence it always was.
        // **An interface member answers through its slot instead**, because
        // `raising_callees_of` cannot answer for it: it has no hierarchy, and neither do
        // two of its three callers -- the copy sets are computed before
        // `collect_hierarchy` runs. So the question "does this site have a raising copy
        // to name" is asked of the one artefact that already encodes the whole answer:
        // the slot. [`raising_member_slots`] numbers it only where **every** class filling
        // it has a copy or cannot raise, which is exactly the condition this needs, and it
        // runs with the hierarchy because that is where the implementors can be named.
        //
        // The symmetric half is [`Self::callee_for`], which dispatches at that slot. Both
        // read the slot rather than re-deriving the family, so a site that names an index
        // and a table that fills one cannot disagree.
        if let Some((root, key)) = interface_member_of(self.snapshot, self, self.hierarchy, call)
            && self.hierarchy.slot_for(root, &key, true).is_some()
        {
            return true;
        }
        let callees = raising_callees_of(self.snapshot, self, call);
        !callees.is_empty() && callees.iter().all(|at| self.raising.contains(at))
    }

    /// Whether every accessor `access` may run that can raise has a raising copy to
    /// name. One that cannot raise has none and needs none: each call names the
    /// entry of the accessor it runs ([`Self::accessor_suffix`]). `None` where none
    /// can raise, for a call, and for an access through `super`, which has one.
    fn accessors_have_raising_copies(&self, access: NodeId) -> Option<bool> {
        if !self.super_accessor_declarations(access).is_empty() {
            return None;
        }
        // The one its member is of, while an arm of a keyed access is lowered.
        let member = self.selected_at(access).map(|selected| &selected.name);
        let mut families = self
            .hierarchy
            .access_families
            .at(access)
            .filter(|family| member.is_none_or(|member| family.key(false).key.is_name(member)))
            .peekable();
        let named = if families.peek().is_some() {
            self.accessors_beside_a_family(access)
        } else {
            self.accessed_accessor_symbols(access)
        };
        let mut named = named
            .into_iter()
            .filter(|symbol| self.throwing.contains(symbol))
            .peekable();
        if families.peek().is_none() && named.peek().is_none() {
            return None;
        }
        Some(
            families.all(|family| {
                [false, true]
                    .into_iter()
                    .filter(|writes| !writes || family.writes.is_some())
                    .all(|writes| {
                        self.hierarchy
                            .slots
                            .contains_key(&(family.face, family.key(writes), true))
                    })
            }) && named
                .flat_map(|symbol| self.accessor_declarations_of(symbol))
                .all(|accessor| self.raising.contains(&accessor)),
        )
    }

    /// The sentence a withheld raising slot refuses with, naming the member that withheld it.
    ///
    /// One phrase with two readers -- [`Self::callee_for`] for a method and
    /// [`Self::accessor_callee`] for a `get`/`set` -- because the two said the same thing in
    /// two spellings and neither said **which** member was the cause. `_read`'s read *"which a
    /// subclass overrides"*, and the subclass it meant was `DuplexSide`.
    ///
    /// Falling back to the unnamed form rather than refusing to refuse: the map is filled by
    /// [`raising_member_slots`](super::raising_member_slots) for a family it skipped, and a site can reach here for a family
    /// that was never a candidate at all -- a member nothing overrides, where the slot is absent
    /// because there was nothing to number. Those are different facts and only one has a
    /// withholder.
    pub(super) fn why_the_raising_slot_is_missing(&self, root: TypeId, key: &MemberKey) -> String {
        match self.withheld.get(&(root, key.to_owned())) {
            Some(withholders) => {
                let first = withholders.first().map_or("", String::as_str);
                let (named, them) = match withholders.len() {
                    1 => (format!("`{first}`"), "it"),
                    2 => (format!("`{first}` and one other"), "them"),
                    many => (format!("`{first}` and {} others", many - 1), "them"),
                };
                format!(
                    "{named} can raise and no copy can be made of {them}, so the whole family's \
                     raising slot is withheld -- it is all of them or none, because any of them \
                     may arrive at this site"
                )
            }
            None => "an override of it can raise and no copy of that override can be made, so \
                     the slot has no raising entry"
                .to_owned(),
        }
    }

    /// The **accessor declarations** a member access runs: a `get`, a `set`, or both
    /// where the member declares both.
    ///
    /// By the member symbol's declarations rather than by the node's shape, because
    /// nothing in the syntax of `c.checked` says whether `checked` is a field or a
    /// `get`. A `set` counts: an assignment to one is a call with the same boundary.
    ///
    /// **The declarations and not a boolean**, because an accessor has a raising copy
    /// now and every set keyed on "the declaration a copy belongs to" has to be able
    /// to name it -- which is [`a_raising_callee_of`](super::raising_copies::a_raising_callee_of)'s sentence, one construct over.
    /// [`Self::reads_an_accessor`] is this asked as a question.
    pub(super) fn accessors_run_by(&self, node: NodeId) -> Vec<NodeId> {
        let direct = self.super_accessor_declarations(node);
        if !direct.is_empty() {
            return direct;
        }
        if self.hierarchy.access_families.at(node).next().is_some() {
            return self
                .hierarchy
                .access_families
                .at(node)
                .flat_map(access_families::Family::accessors)
                .chain(
                    self.accessors_beside_a_family(node)
                        .into_iter()
                        .flat_map(|symbol| self.accessor_declarations_of(symbol)),
                )
                .collect();
        }
        self.accessed_accessor_symbols(node)
            .into_iter()
            .flat_map(|symbol| self.accessor_declarations_of(symbol))
            .collect()
    }

    /// The symbols of the accessors a member access runs, which is what the throw
    /// analysis is keyed by: [`Self::accessors_run_by`] asked for symbols rather than
    /// declarations, from the same derivation, and asked **once** -- every walk that
    /// wants to know whether an access is a call also wants what it calls.
    ///
    /// `None` for an access that runs no accessor. `Some` and empty is an access
    /// family whose suppliers have no symbol to ask about, which a caller answers
    /// "can raise", as it does an unresolved callee.
    pub(super) fn accessor_symbols_run_by(&self, node: NodeId) -> Option<Vec<u32>> {
        let direct = self.super_accessor_declarations(node);
        if !direct.is_empty() {
            return Some(
                direct
                    .into_iter()
                    .filter_map(|member| self.member_symbol(member))
                    .collect(),
            );
        }
        if self.hierarchy.access_families.at(node).next().is_some() {
            let families = || self.hierarchy.access_families.at(node);
            let beside = self.accessors_beside_a_family(node);
            let runs_one = !beside.is_empty()
                || families()
                    .flat_map(access_families::Family::accessors)
                    .next()
                    .is_some();
            return runs_one.then(|| {
                families()
                    .flat_map(access_families::Family::symbols)
                    .chain(beside)
                    .collect()
            });
        }
        let symbols = self.accessed_accessor_symbols(node);
        (!symbols.is_empty()).then_some(symbols)
    }

    /// The accessor symbols a property or element access names, outside an access
    /// family, and those a node runs without naming them
    /// ([`Self::accessor_symbols_read_in_bulk`]).
    ///
    /// **Through the receiver's type and the member key first**, which is how lowering
    /// resolves the same access (`accessor_callee`, through the hierarchy by type and
    /// [`PropertyKey`](nts_semantic_schema::PropertyKey)): the type's own record of the
    /// member names its declaration, inherited members included, and
    /// [`Hierarchy::accessor_symbols`] turns an accessor's declaration into its symbol.
    /// The type is every object type the receiver may be
    /// ([`Self::object_types_a_value_may_be`]): lowering resolves `r[kV]` in each copy
    /// of `read<T extends Box>` at the type it put there, and this one analysis has to
    /// answer for all of them, which reading `T` at its bound and at every argument a
    /// copy binds does, and a copy's own builder at its argument alone
    /// (`tests/programs/a-throwing-getter-under-a-computed-key-inside-a-try`'s
    /// `bounded`, `tests/programs/a-type-argument-runs-its-own-members-inside-a-try`'s
    /// `accessor`).
    ///
    /// Only where no such type records the key does the node's own symbol answer, and
    /// only for a dotted access, whose name the checker resolves to the member. An
    /// element access's last child is its key expression: for `r[kV]` its symbol is
    /// the `const kV`, never the member, and asking it made a throwing `get [kV]` no
    /// accessor to either walk while lowering called it inside a `try` with no copy to
    /// name.
    fn accessed_accessor_symbols(&self, node: NodeId) -> Vec<u32> {
        let kind = self.kind_of(node);
        if !matches!(
            kind,
            Some(syntax::PROPERTY_ACCESS_EXPRESSION | syntax::ELEMENT_ACCESS_EXPRESSION)
        ) {
            return self.accessor_symbols_read_in_bulk(node);
        }
        if let Some(member) = self.snapshot.ambient_members.get(&node) {
            return member
                .target
                .map(|symbol| symbol.0)
                .filter(|symbol| self.accessor_declarations_of(*symbol).next().is_some())
                .into_iter()
                .collect();
        }
        if let Some((receiver, key)) = self.member_access_key(node)
            && let Some(ty) = self.snapshot.node_types.get(&receiver)
            && let Some(symbols) = self.accessor_symbols_declared_on(*ty, &key)
        {
            return symbols;
        }
        let keyed = self.keyed_accessor_symbols(node);
        if !keyed.is_empty() {
            return keyed;
        }
        if kind != Some(syntax::PROPERTY_ACCESS_EXPRESSION) {
            return Vec::new();
        }
        self.children(node)
            .last()
            .and_then(|member| self.node(*member).symbol)
            .map(|symbol| symbol.0)
            .filter(|symbol| self.accessor_declarations_of(*symbol).next().is_some())
            .into_iter()
            .collect()
    }

    /// The accessors a node with an access family may run outside it: a node that
    /// takes several members can have a family for some of them only. An access
    /// with one key is its family's.
    pub(super) fn accessors_beside_a_family(&self, node: NodeId) -> Vec<u32> {
        if self.member_reference(node).is_some() {
            self.keyed_accessor_symbols(node)
        } else {
            self.accessor_symbols_read_in_bulk(node)
        }
    }

    /// The accessors `o[k]` may run, where the type of `k` lists names and only
    /// the run knows which: every one of them.
    pub(super) fn keyed_accessor_symbols(&self, node: NodeId) -> Vec<u32> {
        if self.member_access_key(node).is_some() {
            return Vec::new();
        }
        let Some((receiver, keys)) = self.member_access_keys(node) else {
            return Vec::new();
        };
        let Some(ty) = self.snapshot.node_types.get(&receiver) else {
            return Vec::new();
        };
        keys.iter()
            .filter_map(|key| self.accessor_symbols_declared_on(*ty, key))
            .flatten()
            .collect()
    }

    /// The accessors a member `key` of a value of type `ty` may run, over every
    /// object that can be there: the one answer named, keyed and bulk reads ask.
    /// `None` when no object type `ty` may be records the key at all.
    ///
    /// The types a value of `ty` may be say what they declare. A field or a method
    /// under the key is no accessor there, and an interface's property is one
    /// class's field and another's getter, so the classes and literals the program
    /// puts behind each type answer too
    /// ([`Families::accessors_behind`](access_families::Families::accessors_behind)).
    fn accessor_symbols_declared_on(
        &self,
        ty: TypeId,
        key: &nts_semantic_schema::PropertyKey,
    ) -> Option<Vec<u32>> {
        let mut recorded = false;
        let mut symbols = Vec::new();
        for object in self.object_types_a_value_may_be(ty) {
            let Some(TypeKind::Object { properties }) = self
                .snapshot
                .types
                .get(object.0 as usize)
                .map(|record| &record.kind)
            else {
                continue;
            };
            let Some(property) = properties.iter().find(|property| property.name == *key) else {
                continue;
            };
            recorded = true;
            let declared = property
                .declaration
                .and_then(|declaration| self.hierarchy.accessor_symbols.get(&declaration));
            for symbol in declared
                .into_iter()
                .chain(self.accessors_behind(object, key))
            {
                if !symbols.contains(symbol)
                    && self.accessor_declarations_of(*symbol).next().is_some()
                {
                    symbols.push(*symbol);
                }
            }
        }
        recorded.then_some(symbols)
    }

    /// What the objects behind `ty` supply for `key`, at each instance a copy of a
    /// generic body makes of `ty` too.
    fn accessors_behind<'a>(
        &'a self,
        ty: TypeId,
        key: &'a nts_semantic_schema::PropertyKey,
    ) -> impl Iterator<Item = &'a u32> {
        let instances = self.hierarchy.template_instances.get(&ty);
        std::iter::once(ty)
            .chain(instances.into_iter().flatten().copied())
            .flat_map(|at| self.hierarchy.access_families.accessors_behind(at, key))
    }

    /// The accessors `node` may run without naming one: the own properties
    /// `Object.values(o)` and `Object.entries(o)` read, and the members a spread
    /// or an object pattern takes.
    fn accessor_symbols_read_in_bulk(&self, node: NodeId) -> Vec<u32> {
        let mut symbols = Vec::new();
        let mut read = |ty: TypeId, key: &nts_semantic_schema::PropertyKey| {
            for symbol in self
                .accessor_symbols_declared_on(ty, key)
                .into_iter()
                .flatten()
            {
                if !symbols.contains(&symbol) {
                    symbols.push(symbol);
                }
            }
        };
        let rest = self.object_rest_site(node);
        let enumerated = self
            .own_enumeration(node)
            .and_then(|(argument, reads_values)| {
                reads_values
                    .then(|| self.snapshot.node_types.get(&argument).copied())
                    .flatten()
            });
        if let Some(ty) = enumerated.or_else(|| rest.as_ref()?.source_type) {
            let excluded = rest.as_ref().and_then(|rest| rest.excluded.as_ref());
            for object in self.object_types_a_value_may_be(ty) {
                let owners = std::iter::once(object).chain(self.held_as(object));
                for owner in owners {
                    let Some(TypeKind::Object { properties }) = self
                        .snapshot
                        .types
                        .get(owner.0 as usize)
                        .map(|record| &record.kind)
                    else {
                        continue;
                    };
                    for property in properties {
                        if self.declared_in_an_object_literal(property)
                            && !excluded.is_some_and(|keys| keys.contains(&property.name))
                        {
                            read(owner, &property.name);
                        }
                    }
                }
            }
            return symbols;
        }
        for (ty, key) in super::access_family_sites::reads(self, node) {
            read(ty, &key);
        }
        symbols
    }

    /// What a member call or accessor access runs **at each type argument** its
    /// receiver may be, where the receiver's type is a type parameter some copy of its
    /// generic binds: one group per object type the receiver may be
    /// ([`Self::object_types_a_value_may_be`]), holding the named member, stored callable,
    /// or accessors recorded under the key. An unnameable object member is retained
    /// as `Unresolved`, and lowering refuses the call with its existing diagnostic.
    /// `None` for any other site, which the checker's resolution answers as before.
    ///
    /// **The checker resolves such a call at the bound, and a copy does not run the
    /// bound.** `read<T extends Box>(r: T) { return r.m() }` resolves to `Box#m`;
    /// lowering's copy for `T = Other` represents `r` as an `Other` and calls
    /// `Other#m`, which `Other` declares whether or not it extends `Box`. Asked of
    /// `Box#m`, the throw analysis gave `Other#m` no edge, no copy and no flag test,
    /// and its `throw` ended the program from inside a `try` that compiled
    /// (`outcomes/a-structural-type-argument-throws-past-its-bound`). So this one
    /// derivation answers for lowering and the analysis alike: inside a copy (its
    /// builder carries the copy's `sources`) only the copy's own argument, and
    /// outside one the constraint and every argument a copy binds, which is one
    /// reading of a generic body speaking for all its copies.
    ///
    /// **Grouped by type, because a copy runs one type's members.** A copy can carry
    /// its call when nothing at its own argument can raise or everything there has a
    /// copy; asked of all the arguments' members at once, the quiet `Box#m` of one
    /// copy would cost `Other#m`'s copy its caller ([`a_copy_can_contain`](super::a_copy_can_contain)).
    ///
    /// Only parameters a copy binds, so the polymorphic `this` and a generic no copy
    /// instantiates keep the checker's answer, and an access family's suppliers keep
    /// theirs.
    pub(super) fn members_run_at_each_argument(
        &self,
        node: NodeId,
    ) -> Option<Vec<ArgumentMembers>> {
        if self.hierarchy.access_families.at(node).next().is_some() {
            return None;
        }
        let site = self.call_site(node);
        // Static calls still lower to the checker's bound (#915). Keep that
        // same answer here until lowering selects the constructor argument.
        if site.is_some()
            && self
                .snapshot
                .call_targets
                .get(&node)
                .and_then(|target| target.callee)
                .is_some_and(|declaration| {
                    self.node(declaration)
                        .modifiers
                        .contains(nts_semantic_schema::DeclarationModifiers::STATIC)
                })
        {
            return None;
        }
        let access = match site {
            Some(site) => site.method_member(self)?.access,
            None => node,
        };
        let (receiver, key) = self.member_access_key(access)?;
        let ty = *self.snapshot.node_types.get(&receiver)?;
        if !self.a_type_parameter_a_copy_binds(ty) {
            return None;
        }
        let groups: Vec<_> = self
            .object_types_a_value_may_be(ty)
            .into_iter()
            .map(|object| {
                if site.is_some() {
                    let Some(TypeKind::Object { properties }) = self
                        .snapshot
                        .types
                        .get(object.0 as usize)
                        .map(|record| &record.kind)
                    else {
                        return ArgumentMembers::Unresolved;
                    };
                    let Some(property) = properties.iter().find(|property| property.name == key)
                    else {
                        return ArgumentMembers::Unresolved;
                    };
                    let declaration = property.declaration;
                    let symbol =
                        declaration.and_then(|declaration| self.member_symbol(declaration));
                    // Storage has a callable value and an ABI even when a mapped
                    // property has no authored declaration or supplier symbol.
                    if self.literal_member_is_storage(object, &key)
                        || declaration.is_some_and(|declaration| {
                            self.kind_of(declaration) == Some(syntax::GET_ACCESSOR)
                        })
                    {
                        ArgumentMembers::Stored(symbol)
                    } else if let (Some(declaration), Some(_)) = (declaration, symbol) {
                        ArgumentMembers::Named(vec![self.implementation_of(declaration)])
                    } else {
                        ArgumentMembers::Unresolved
                    }
                } else {
                    ArgumentMembers::Named(
                        self.accessor_symbols_declared_on(object, &key)
                            .into_iter()
                            .flatten()
                            .flat_map(|symbol| self.accessor_declarations_of(symbol))
                            .collect(),
                    )
                }
            })
            .collect();
        // Primitive and array arguments have no object member declaration here;
        // their existing builtin/array lowering remains authoritative.
        (!groups.is_empty()).then_some(groups)
    }

    /// Whether a value of `ty` may be a type parameter that a copy of its generic
    /// binds: this builder's own copy, or any copy the program makes.
    ///
    /// **Never the polymorphic `this`.** A copy can bind it -- a generic method's
    /// instance pins its receiver's class -- but only to its class or a subclass,
    /// whose members the override edges already answer for from the class's own,
    /// and the class's methods are lowered as written for every other receiver. Read
    /// at its copies, `this._read(n)` in `Readable#read` named `Readable#_read` and
    /// two subclasses' overrides as separate callees, and its refusal changed cause
    /// in `runtime/node/http` and `process` for no change in what runs.
    fn a_type_parameter_a_copy_binds(&self, ty: TypeId) -> bool {
        let mut seen = rustc_hash::FxHashSet::default();
        let mut pending = vec![ty];
        while let Some(at) = pending.pop() {
            if !seen.insert(at) {
                continue;
            }
            match self
                .snapshot
                .types
                .get(at.0 as usize)
                .map(|record| &record.kind)
            {
                Some(TypeKind::TypeParameter { is_this: false, .. })
                    if self.sources.contains_key(&at)
                        || self.hierarchy.parameter_sources.contains_key(&at) =>
                {
                    return true;
                }
                Some(TypeKind::Union(members) | TypeKind::Intersection(members)) => {
                    pending.extend(members.iter());
                }
                _ => {}
            }
        }
        false
    }

    /// The symbol the throw analysis asks about a member declaration by: an accessor's
    /// from [`Hierarchy::accessor_symbols`](super::Hierarchy::accessor_symbols), and a
    /// method's through its name, as [`a_method_under_a_computed_key`] reads one.
    pub(super) fn member_symbol(&self, member: NodeId) -> Option<u32> {
        if let Some(symbol) = self.hierarchy.accessor_symbols.get(&member) {
            return Some(*symbol);
        }
        self.node(self.name_node(member)?)
            .symbol
            .map(|symbol| self.denoted_symbol(symbol).0)
    }

    /// A symbol's `get` and `set` declarations, less an Objective-C binding's.
    pub(super) fn accessor_declarations_of(
        &self,
        symbol: u32,
    ) -> impl Iterator<Item = NodeId> + '_ {
        self.snapshot
            .symbols
            .get(symbol as usize)
            .into_iter()
            .flat_map(|symbol| symbol.declarations.iter().copied())
            .filter(|at| {
                matches!(
                    self.kind_of(*at),
                    Some(syntax::GET_ACCESSOR | syntax::SET_ACCESSOR)
                ) && !self.an_objective_c_accessor(*at)
            })
    }

    /// Whether a member access runs an **accessor**, and is therefore a call.
    pub(super) fn reads_an_accessor(&self, node: NodeId) -> bool {
        self.accessor_symbols_run_by(node).is_some()
    }

    /// Whether any of the accessors a member access runs can raise, given their
    /// symbols from [`Self::accessor_symbols_run_by`].
    ///
    /// Ask about the accessor's own symbols. An access's first child is its
    /// receiver, which says nothing about whether the accessor can throw. A
    /// quiet getter needs neither a raising copy nor a flag test.
    fn an_accessor_that_can_raise(&self, symbols: &[u32]) -> bool {
        // An accessor with no symbol to ask about is answered "can", as an unresolved
        // callee is: a wrong "cannot" is the escape, a wrong "can" a refusal.
        symbols.is_empty() || symbols.iter().any(|symbol| self.throwing.contains(symbol))
    }

    /// Whether an accessor is a binding's for an Objective-C property or a
    /// framework's constant: declared, with no body, in an `objc:` module. Its
    /// read is a message or a load of an extern variable, and neither can
    /// raise into TypeScript -- native code cannot, which `calls_compiled_code`
    /// says of every C call. So `try { label.text } catch {}` needs no handler
    /// edge for it. A class the program writes over an Objective-C one has a
    /// body, and is compiled code like any other.
    fn an_objective_c_accessor(&self, accessor: NodeId) -> bool {
        !self
            .children(accessor)
            .into_iter()
            .any(|part| self.kind_of(part) == Some(syntax::BLOCK))
            && self.in_objc_module(accessor)
    }

    /// Whether a call or `new` reaches a function this program compiles.
    ///
    /// The question behind it is "could this raise a `throw`", and only compiled
    /// code can: a runtime helper aborts rather than throwing, and a provided
    /// error's constructor is emitted inline. A callee with no declarations in
    /// the snapshot is the host's, and a `new` of a provided error is this
    /// compiler's own.
    fn calls_compiled_code(&self, call: NodeId) -> bool {
        if erased_calls::inline_method(self, call) || self.intrinsic_constructor_check(call) {
            return false;
        }
        if self.calls_intrinsic_callback(call) {
            return true;
        }
        // A function value of this program, called through `call` or `apply`.
        if self.through_call_or_apply(call).is_some() {
            return true;
        }
        // A bound foreign member, reached through the binding table. It can
        // raise, and the premise above -- "only compiled code can" -- was
        // written before there was a backend where that is false. A Java method
        // throws; the JVM session found `try { c.parse("abc") } catch {}`
        // compiling clean, emitting no exception table, and aborting where node
        // prints the caught value.
        //
        // **Any** bound member, not only one declaring `throws`. Java's
        // unchecked exceptions are in no `throws` clause -- a
        // `NullPointerException` out of a getter is the ordinary case -- so
        // reading the declaration would be right about the declared half and
        // silently permissive about the rest.
        //
        // Native C is deliberately *not* this. A C function cannot unwind into
        // TypeScript: `tests/interop/native-callback` shows the converse on
        // purpose, containing a `throw` inside a bridge because `longjmp` past a
        // foreign frame skips what it holds. Refusing here would take away every
        // `try` holding a native call. The two are separated by construction
        // rather than by a check: this table is keyed by a *binding*
        // declaration, its `ForeignKind` is `Static`/`Virtual`/`Interface`/
        // `Special`/`Field`/`StaticField` -- JVM member kinds -- and nothing
        // native writes to it, so a C-only program asks an empty map.
        //
        // The same lookup `Callee::External` is resolved with, so this and
        // codegen answer one question rather than two that can disagree.
        if let Some(declaration) = self
            .snapshot
            .call_targets
            .get(&call)
            .and_then(|target| target.callee)
        {
            let at = self.location(declaration);
            if self.foreign.contains_key(&(at.file.0, at.span.end)) {
                return true;
            }
        }
        // Native lowering owns the boundary. For example, HRESULT lowering
        // turns a failed status into a throw in the caller's current handler.
        if self.native_method(call).is_some() {
            return false;
        }
        if let Some(dispatch) = self.method_raising_at(call) {
            return !matches!(
                dispatch,
                MethodRaisingDispatch::Quiet | MethodRaisingDispatch::RefusedByOrdinaryDispatch
            );
        }
        if super::interfaces::checked_optional_family(self, call).is_some() {
            return self.an_interface_member_that_can_raise(call);
        }
        // A method a copy's argument declares, rather than the bound's the checker
        // named: inside a copy, that copy's own ([`Self::members_run_at_each_argument`]).
        if let Some(groups) = self.members_run_at_each_argument(call) {
            return groups.iter().any(|group| match group {
                ArgumentMembers::Named(members) => members
                    .iter()
                    .filter_map(|member| self.member_symbol(*member))
                    .any(|symbol| self.throwing.contains(&symbol)),
                ArgumentMembers::Stored(_) => true,
                ArgumentMembers::Unresolved => false,
            });
        }
        let Some(site) = self.invocation(call) else {
            return false;
        };
        if a_value_held_callee(self.snapshot, self, CalleeOrigin::GetterResultOf(call))
            || (!site.construct && self.invokes_member_value(site))
        {
            return true;
        }
        let callee = site.callee;
        // An indirect callee -- `fns[0]()`, `this.handler()` -- has no symbol to
        // ask, and what it reaches is exactly what cannot be known here. Treated
        // as compiled, because the alternative is to assume the one thing this
        // refusal exists because the compiler cannot establish.
        // A method under a computed key is asked by its own symbol, as
        // `a_call_that_can_raise` asks it: the prediction and this verifier have to
        // give one answer ([`a_method_under_a_computed_key`]).
        let Some(symbol) = site
            .reference_symbol(self, callee)
            .or_else(|| a_method_under_a_computed_key(self, call, callee))
        else {
            return true;
        };
        let Some(record) = self.snapshot.symbols.get(symbol.0 as usize) else {
            return true;
        };
        if record
            .name
            .public_name()
            .is_some_and(crate::hir::builtin::is_error)
        {
            return false;
        }
        // **A symbol is not the same as a function**, and the escape hatch above
        // missed the common case for exactly that reason. `component(props)`
        // where `component` is a *parameter* has a symbol, so it never reached
        // the "no symbol" arm -- and a parameter's symbol is in no `throwing`
        // set, because that set holds functions whose body throws. So the call
        // answered "cannot raise", the `try` around its caller compiled, and the
        // throw escaped **silently**.
        //
        // Reported by the React lane, where it is the whole render path: every
        // function component is called through a value. Their reduction compiles
        // and then declines 6 of 29 cases -- the negative inputs, where node
        // answers -1 and the compiled program has no answer at all.
        //
        // So the question is asked of the *declarations* and not of the symbol's
        // membership: if nothing this symbol declares is a function, the callee
        // arrived as a value and what it reaches "is exactly what cannot be known
        // here" -- which is the sentence the arm above already gives for the
        // no-symbol spelling, now given for both.
        // **A parameter is not a function, and asking a symbol's membership said
        // it could not raise.** `throwing` holds symbols whose *declarations*
        // contain a body that throws; a parameter's symbol has no such
        // declaration, so `fn()` inside `try { fn() } catch` answered "cannot
        // raise", the `try` compiled, and a throw raised by whatever was passed
        // in **escaped the handler with no diagnostic anywhere**:
        //
        //     function call(fn: () => void): number {
        //       try { fn(); } catch (e) { return 1; }
        //       return 0;
        //     }
        //     call(() => { throw new TypeError("x"); })   // node: 1. this: aborts
        //
        // The comment above this line described the fix -- *"if nothing this
        // symbol declares is a function, the callee arrived as a value"* -- and
        // the code asked `!declarations.is_empty()` instead, which is true of a
        // parameter. A sentence describing a repair that is not there is worse
        // than no sentence: it is why this went unfound through the React lane's
        // report of the *same shape* one spelling over.
        //
        // **Any value, not only a parameter, and asked of the one predicate the other
        // readers ask.** This arm once matched `PARAMETER` alone, and its comment
        // admitted the rest: "a callee held in a *variable* (`const h = cb; try { h()
        // }`) has the same hole and no witness yet". The witness is
        // `tests/programs/a-stored-callback-reaches-its-supplied-handler`:
        // `const callback = this.subscribers[i]; try { callback(n) } catch …` read as
        // unable to raise, `call_within` neither handled nor refused it, the `try`
        // lowered with no handler at all, and the stored callback's `throw` ended the
        // program where node runs the `catch`. [`a_value_held_callee`] is what
        // `a_call_that_can_raise`, `a_copy_can_contain` and the body verifier already
        // read, in the same order: a symbol that names a body is asked its own answer
        // below, and only one that holds a value arriving at run time is unresolved.
        //
        // A plain non-throwing function keeps compiling, which is
        // `tests/programs/array-buffer`'s shape, and an imported function's local
        // symbol declares an import specifier, which holds no value, so a
        // cross-module `try` keeps its own answer below.
        //
        // **Unless it is a promise settler**, which is a parameter and is *not a
        // call*: `lower_settler_call` inlines `resolve(v)` into the executor, so
        // there is no callee and nothing to raise. Without this exclusion the
        // refusal took out **246 functions** in `tests/interop/gtk-gir` -- every
        // generated `*_promise` wrapper, whose body is a `try` around the settler
        // it was handed. The gate's interop step is what said so; the corpus
        // census did not, because the GIR bindings are not in it.
        if !self.settlers.contains_key(&symbol.0)
            && !a_callee_with_a_body(self.snapshot, self, symbol.0)
            && a_value_held_callee(self.snapshot, self, CalleeOrigin::Symbol(symbol.0))
        {
            return true;
        }
        // **An interface's member signature has no body, so it is in no throwing set --
        // and the implementors are what the call reaches.** See
        // [`Self::an_interface_member_that_can_raise`]: without it, a `try` around a call
        // on an interface-typed receiver compiled with no handler edge and no diagnostic.
        if self.an_interface_member_that_can_raise(call) {
            return true;
        }
        // Not merely "compiled", but **can raise**. `bounded(n)` inside a `try`
        // is a compiled call and a pure one, and refusing it would take a
        // working example away to fix a defect it does not have --
        // `tests/programs/array-buffer` is exactly that shape and caught this.
        !record.declarations.is_empty() && self.throwing.contains(&symbol.0)
    }

    /// Whether this call reaches a member declared on an **interface**, which some class
    /// in this program implements with a body that can raise.
    ///
    /// `sink.take(n)` where `sink: Sink` resolves to `Sink.take`, a `MethodSignature`
    /// with no body -- so it is in no [`Throwing`](super::Throwing) set, [`Self::calls_compiled_code`]
    /// answered "not compiled code", and the `try` around it compiled with **no handler
    /// edge and no diagnostic**: `nts: uncaught RangeError` on 10 of 29 cases where node
    /// answers `-1`. `outcomes/a-try-around-a-call-on-an-interface-typed-receiver` is the
    /// record, with the same call at the *class* type as its measured control.
    ///
    /// **Asked of the implementors rather than of the signature**, which is the only
    /// honest reading: a body-less declaration says nothing about what runs. The
    /// alternative -- treating any callee with no body here as able to raise -- is the
    /// blunt rule, and it was measured at **+32 refusals per module** because that is
    /// also what `arr.push` looks like.
    ///
    /// It needs no test for whether the program *declared* the interface:
    /// [`super::members_filling`] finds the classes that both descend from it (which
    /// [`Hierarchy::descends_from`](super::Hierarchy::descends_from) answers through `implements_transitively`) and declare
    /// the member, and a frontend-carried face like `Array` has none in this program.
    /// One fewer question asked, and the one asked is the one that matters.
    ///
    /// The two helpers are [`raising_member_slots`](super::raising_member_slots)', unchanged: *which declarations fill
    /// this root's key*, and *can this declaration raise*. A dispatch root is a base class
    /// or an interface and the slot machinery never cared which, so neither does this.
    fn an_interface_member_that_can_raise(&self, call: NodeId) -> bool {
        let Some((ty, key)) = interface_member_of(self.snapshot, self, self.hierarchy, call) else {
            return false;
        };
        interface_family_can_raise(self.snapshot, self, self.hierarchy, self.throwing, ty, &key)
    }

    /// The test a call that named a raising copy is followed by.
    ///
    /// ```text
    ///   %r = call.extern nts_raising()
    ///   br %r != 0, took, carry_on
    /// took:
    ///   %v = call.extern nts_raise_take()
    ///   jump handler(%v, ...)        -- or, with no handler here, a `ret`
    /// carry_on:
    ///   ...
    /// ```
    ///
    /// **Immediately after the call and not at the end of the statement.** The
    /// callee returned a value of the right width and no meaning, so anything
    /// between the call and the test would read it: `f(g())` with `g` raising
    /// would call `f` with a zero. One block boundary per call that can raise,
    /// and none anywhere else in the program.
    ///
    /// `took` exists so that `nts_raise_take` runs only on the raising path.
    /// Clearing the flag is what makes it correct to test again at the next
    /// call, and doing it unconditionally would clear a raise nobody has seen.
    ///
    /// With no handler in this body the branch returns instead, leaving the
    /// flag set for this function's own caller to find. That is reachable only
    /// inside a raising copy, whose callers all test -- see [`Self::raises`].
    pub(super) fn test_for_a_raise(&mut self, id: NodeId) {
        self.test_after_call(id, self.tested_for_a_raise(id));
    }

    pub(super) fn test_after_call(&mut self, id: NodeId, raises: bool) {
        if raises {
            let origin = self.origin(id);
            self.emit_the_raise_test(&origin);
        }
        // **A call that cannot return comes back only by raising**, so the
        // not-raised branch is unreachable and says so. It used to carry on, and
        // whatever the caller did next with the `never` value -- `ret %1` for
        // `() => fail()`, a `convert` for `c ? fail() : n` -- reached every
        // backend, which refuses to materialise one (C NTS2002, the JVM NTS4001),
        // and the closure's raising copy was declined. The rest of the
        // expression is lowered into a block nothing enters, which
        // `prune_unreachable_blocks` removes before a backend sees it.
        if self.type_of(id) == Some(HirType::Never) {
            self.terminate(Terminator::Unreachable);
            let after = self.new_block();
            self.switch_to(after);
        }
    }

    /// Whether a `throw` raised here would reach a handler **in this function**.
    ///
    /// The same walk [`Self::emit_the_raise_test`] makes over `exits`, asked *before* anything
    /// is emitted -- so a site that cannot carry a raise can refuse instead of emitting a step
    /// that drops one.
    ///
    /// **`self.raises` is deliberately not part of it, and the measurement is why.** A raising
    /// copy carries a raise to its caller, so by that reasoning a guarded step inside one should
    /// refuse too -- and a refusal inside a *closure's* raising variant is not a compile-time
    /// refusal at all: `lower_wanted_closures` turns it into `refuses_to_cross`' abort shell, so
    /// a `try` reaching that closure stops the program **at run time**. Measured at two recorded
    /// test262 cases, one of which was a **pass**
    /// (`for-of/generator-next-error.js`, `pass -> no-verdict (crash)`).
    ///
    /// So a refusal inside a raising body is not free the way one at a site is: it trades a
    /// wrong answer for a crash, which is the worse direction. The copy case stays recorded
    /// rather than refused -- `outcomes/a-generator-passed-in-and-stepped-inside-a-try-ends-the-
    /// program` is it -- and what closes it is a raising resumption slot, not a refusal.
    pub(super) fn a_handler_in_this_function_would_catch(&self) -> bool {
        self.exits
            .iter()
            .any(|exit| matches!(exit, Exit::Handler(_)))
    }

    /// Whether a `try` in this function would catch a throw from here: a
    /// handler other than the one a walk pushes over its body to close what it
    /// walks ([`Self::lower_closing_body`]), which rethrows once it has, and the
    /// one around an async generator's whole body, where a throw becomes a
    /// rejection. A step that cannot carry its throw ends the program there, as
    /// it does in any `async` function.
    pub(super) fn a_try_in_this_function_would_catch(&self) -> bool {
        self.exits
            .iter()
            .enumerate()
            .skip(usize::from(self.async_body.is_some()))
            .any(|(at, exit)| matches!(exit, Exit::Handler(_)) && self.closes_at(at).is_none())
    }

    /// Whether a throw from here would close a walk in this function, and the
    /// close runs code: an iterator's `return()`, or a generator's `finally`
    /// ([`Self::closing_runs_code`]). A generator whose close runs nothing loses
    /// nothing to a throw that ends the program.
    pub(super) fn a_walk_closed_from_here_runs_code(&self) -> bool {
        (0..self.exits.len()).any(|at| match self.closes_at(at) {
            Some(Exit::Generator(close)) => self.closing_runs_code(close.frame),
            Some(Exit::Arrived(arrived)) => self.closing_arrived_runs_code(arrived),
            Some(Exit::AsyncGenerator(close)) => self.closing_runs_code(close.frame),
            Some(Exit::FromSync(from)) => self.closing_from_sync_runs_code(from),
            Some(_) => true,
            None => false,
        })
    }

    /// The walk whose closing handler is the exit at `at`, if it is one.
    fn closes_at(&self, at: usize) -> Option<&Exit> {
        if !matches!(self.exits.get(at), Some(Exit::Handler(_))) {
            return None;
        }
        at.checked_sub(1)
            .map(|before| &self.exits[before])
            .filter(|exit| {
                matches!(
                    exit,
                    Exit::Iterator(_)
                        | Exit::Generator(_)
                        | Exit::Arrived(_)
                        | Exit::AsyncGenerator(_)
                        | Exit::FromSync(_)
                )
            })
    }

    /// The test itself, given an origin: the half a body this compiler *builds*
    /// needs, where there is no call node to ask about.
    ///
    /// See [`Self::test_for_a_raise`] for the shape and for why it goes immediately
    /// after the call. Split out for the forwarding body of a wrapper, whose only
    /// statement is a call it was never given a node for.
    pub(super) fn emit_the_raise_test(&mut self, origin: &Origin) {
        if self.probing_cut_writes() && self.is_terminated() {
            return;
        }
        let origin = origin.clone();
        let flag = self.runtime_call(
            "nts_raising",
            Vec::new(),
            HirType::Int {
                bits: 32,
                signed: true,
            },
            origin.clone(),
        );
        let zero = self.push(
            OpKind::ConstInt(0),
            HirType::Int {
                bits: 32,
                signed: true,
            },
            origin.clone(),
        );
        let raised = self.push(
            OpKind::Binary {
                op: BinOp::Ne,
                lhs: flag,
                rhs: zero,
            },
            HirType::Bool,
            origin.clone(),
        );
        let took = self.new_block();
        let carry_on = self.new_block();
        self.terminate(Terminator::Branch {
            cond: raised,
            then_target: took,
            then_args: Vec::new(),
            else_target: carry_on,
            else_args: Vec::new(),
        });
        self.switch_to(took);
        let caught_at = self
            .exits
            .iter()
            .rposition(|exit| matches!(exit, Exit::Handler(_)));
        if let Some(at) = caught_at {
            let thrown = self.runtime_call("nts_raise_take", Vec::new(), HirType::Erased, origin);
            let mut target = match &self.exits[at] {
                Exit::Handler(frame) => frame.block,
                _ => unreachable!("rposition found a handler"),
            };
            if target.is_none() {
                let block = self.new_block();
                if let Exit::Handler(frame) = &mut self.exits[at] {
                    frame.block = Some(block);
                }
                target = Some(block);
            }
            let Some(target) = target else {
                unreachable!("just created above")
            };
            let edge = Edge {
                from: self.current,
                thrown,
                bindings: self.bindings.clone(),
            };
            if let Exit::Handler(frame) = &mut self.exits[at] {
                frame.edges.push(edge);
            }
            self.terminate(Terminator::Jump {
                target,
                args: Vec::new(),
            });
        } else {
            let value = self.raised_return(&origin);
            self.terminate(Terminator::Return(value));
        }
        self.switch_to(carry_on);
    }

    /// A call into the C runtime.
    ///
    /// The prototype the backend emits comes from the header, not from this
    /// call site, so an argument that specialization narrowed to an integer
    /// converts at the call the way C converts any argument to a declared
    /// parameter type. Nothing here has to pin its operands to `double`.
    /// What a raising copy returns on the path where it raised.
    ///
    /// **The value is never read.** Its caller tests `nts_raising` first and
    /// goes to its handler, so this exists because a `Return` needs an operand
    /// of the declared type and for no other reason. Zero rather than
    /// `undefined`: a slot of the function's own return type costs one constant
    /// and keeps the function's signature the one every other caller sees,
    /// where an erased `undefined` would change it.
    ///
    /// `None` for a `void` function, which is a `Return` with no operand, and
    /// for a `never` one, which does not return.
    ///
    /// **Every other type has a constant, and needs one.** This used to answer
    /// `None` for a native pointer and a `bigint` too, under a comment calling
    /// both unreachable because `raising_copies` only copies a plain function.
    /// A plain function returns a native pointer as readily as anything: the
    /// GTK corpus harness's recursive `firstButton(widget): GtkButton | null`,
    /// reached from a signal handler, was a raising copy with a bare `ret` on
    /// its raised path -- `ReturnType { found: None }`, invalid HIR in 56 of
    /// the corpus's 59 programs.
    pub(super) fn raised_return(&mut self, origin: &Origin) -> Option<ValueId> {
        self.record_cut_raising_exit();
        let returns = self.returns.clone();
        let kind = match &returns {
            HirType::Bool => OpKind::ConstBool(false),
            // A `bigint` zero is spelled `ConstInt` at its own type, as
            // `lower_absent` spells one.
            HirType::Int { .. } | HirType::BigInt => OpKind::ConstInt(0),
            HirType::Float { .. } => OpKind::ConstFloat(0.0),
            HirType::Erased | HirType::PossiblyUndefined(_) => OpKind::ConstUndefined,
            // A null reference, which is what `nts_uncaught`'s own `detail`
            // argument uses for "no string here": the slot has the right width
            // and nothing reads it. A native pointer's null is the same word.
            HirType::Managed(_) | HirType::NativePointer(_) => OpKind::ConstNull,
            HirType::Void | HirType::Never => return None,
        };
        let mut origin = origin.clone();
        if self
            .generator
            .as_ref()
            .is_some_and(|frame| frame.kind == super::GeneratorKind::Sync)
        {
            // Both resumptions use the same suspension points. Only the
            // ordinary entry terminates the program at this exceptional exit.
            origin.generated = Some(nts_semantic_schema::GeneratedReason::ExceptionCleanup);
        }
        Some(self.push(kind, returns, origin))
    }
}
