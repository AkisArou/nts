//! Build value-producing joins and short-circuit branches, using static branch facts where proved.

use super::indexed_reads::IndexUse;
use super::literals::enum_member;
use super::module_namespaces::{denotes_a_module, module_export_symbol};
use super::snapshot_queries::{binding_is_immutable, names_a_member};
use super::{
    Absent, BlockId, Branch, Diagnostic, FuncBuilder, HirType, LiteralValue, ManagedType, NodeId,
    OpKind, Origin, SemanticSnapshot, Terminator, TypeId, TypeKind, UnOp, ValueId,
    an_unchosen_collection, chooses, named_representation, syntax, through_parentheses,
};
use nts_semantic_schema::{VariableKind, walk};
use rustc_hash::FxHashMap;

/// Decide a Boolean on normal completion, asking for leaves only in
/// evaluation order. The caller supplies the facts available at its stage.
pub(crate) fn decided_boolean(
    snapshot: &SemanticSnapshot,
    condition: NodeId,
    mut leaf: impl FnMut(NodeId) -> Option<bool>,
) -> Option<bool> {
    decide(snapshot, condition, &mut leaf, 0)
}

fn decide(
    snapshot: &SemanticSnapshot,
    condition: NodeId,
    leaf: &mut impl FnMut(NodeId) -> Option<bool>,
    depth: u32,
) -> Option<bool> {
    if depth > 16 {
        return None;
    }
    if walk::kind_of(snapshot, condition) == Some(syntax::BINARY_EXPRESSION)
        && let Some(operator) = walk::child(snapshot, condition, "operatorToken")
    {
        let short = match walk::kind_of(snapshot, operator) {
            Some(syntax::AMPERSAND_AMPERSAND_TOKEN) => false,
            Some(syntax::BAR_BAR_TOKEN) => true,
            _ => return leaf(condition),
        };
        let left = walk::child(snapshot, condition, "left")?;
        let answer = decide(snapshot, left, leaf, depth + 1)?;
        return if answer == short {
            Some(short)
        } else {
            let right = walk::child(snapshot, condition, "right")?;
            decide(snapshot, right, leaf, depth + 1)
        };
    }
    leaf(condition)
}

/// A checked boolean literal whose reads have a snapshot-time proof.
/// The answer holds on normal completion, even if evaluation has effects.
pub(crate) fn checked_boolean(snapshot: &SemanticSnapshot, condition: NodeId) -> Option<bool> {
    let ty = snapshot.node_types.get(&condition)?;
    let TypeKind::Literal(LiteralValue::Boolean(known)) = &snapshot.types.get(ty.0 as usize)?.kind
    else {
        return None;
    };
    if super::missing_entries::denies_a_missing_entry(snapshot, condition) {
        return None;
    }
    let mut pending = vec![condition];
    while let Some(node) = pending.pop() {
        let record = snapshot.nodes.get(node.0 as usize)?;
        let kind = walk::kind_of(snapshot, node);
        // A closure can write a binding without the checker seeing the
        // assignment. A live import can change when another module writes it.
        if kind == Some(syntax::IDENTIFIER)
            && !names_a_member(snapshot, node)
            && !record
                .symbol
                .is_some_and(|symbol| binding_is_immutable(snapshot, symbol))
        {
            return None;
        }
        let scope_receiver = match kind {
            Some(syntax::PROPERTY_ACCESS_EXPRESSION | syntax::ELEMENT_ACCESS_EXPRESSION) => {
                let receiver = walk::child(snapshot, node, "expression")?;
                let name = through_parentheses(snapshot, receiver);
                if denotes_a_module(snapshot, name) {
                    let export = module_export_symbol(snapshot, node, name)?;
                    if !binding_is_immutable(snapshot, export) {
                        return None;
                    }
                    // This receiver is a path of namespace names. Its bracket
                    // keys still evaluate and need the same binding proof.
                    namespace_keys(snapshot, name, &mut pending)?;
                    Some(receiver)
                } else if walk::kind_of(snapshot, receiver) == Some(syntax::IDENTIFIER)
                    && enum_member(snapshot, node).is_some()
                {
                    // Lowering emits the enum member as a literal.
                    Some(receiver)
                } else {
                    // An alias can write a field even through a different
                    // static type. HIR can fold from the stores it sees.
                    return None;
                }
            }
            _ => None,
        };
        pending.extend(
            record
                .children
                .iter()
                .copied()
                .filter(|&child| Some(child) != scope_receiver),
        );
    }
    Some(*known)
}

fn namespace_keys(
    snapshot: &SemanticSnapshot,
    mut name: NodeId,
    pending: &mut Vec<NodeId>,
) -> Option<()> {
    loop {
        match walk::kind_of(snapshot, name)? {
            syntax::IDENTIFIER => return Some(()),
            syntax::PROPERTY_ACCESS_EXPRESSION => {}
            syntax::ELEMENT_ACCESS_EXPRESSION => {
                pending.push(walk::child(snapshot, name, "argumentExpression")?);
            }
            _ => return None,
        }
        name = through_parentheses(snapshot, walk::child(snapshot, name, "expression")?);
        if !denotes_a_module(snapshot, name) {
            return None;
        }
    }
}

/// A condition's own logical connective, which [`FuncBuilder::lower_jumps`]
/// lowers as branches.
#[derive(Clone, Copy)]
pub(super) enum Connective {
    And(NodeId, NodeId),
    Or(NodeId, NodeId),
    Not(NodeId),
}

#[derive(Default)]
pub(super) struct BindingJoin {
    pub(super) live: FxHashMap<u32, ValueId>,
    pub(super) first_args: Vec<ValueId>,
    pub(super) second_args: Vec<ValueId>,
}

impl BindingJoin {
    pub(super) fn single(live: FxHashMap<u32, ValueId>) -> Self {
        Self {
            live,
            ..Self::default()
        }
    }
}

impl FuncBuilder<'_> {
    /// Join the local bindings visible on entry to a two-predecessor block.
    ///
    /// A value both predecessors carry already dominates the join, even if it
    /// differs from the value on entry. Only disagreements need parameters.
    pub(super) fn join_bindings(
        &mut self,
        id: NodeId,
        merge: BlockId,
        origin: &Origin,
        mut live: FxHashMap<u32, ValueId>,
        first: &FxHashMap<u32, ValueId>,
        second: &FxHashMap<u32, ValueId>,
    ) -> Result<BindingJoin, Diagnostic> {
        let mut disagreements = Vec::new();
        for (&symbol, entering) in &mut live {
            let first = first.get(&symbol).copied().unwrap_or(*entering);
            let second = second.get(&symbol).copied().unwrap_or(*entering);
            if first == second {
                *entering = first;
            } else {
                disagreements.push((symbol, first, second));
            }
        }

        // Parameter and argument order must be independent of hash map order.
        disagreements.sort_unstable_by_key(|&(symbol, _, _)| symbol);
        let mut first_args = Vec::with_capacity(disagreements.len());
        let mut second_args = Vec::with_capacity(disagreements.len());
        for (symbol, first, second) in disagreements {
            let ty = self.merged_type(id, symbol, first, second)?;
            live.insert(symbol, self.push_block_param(merge, ty, origin.clone()));
            first_args.push(first);
            second_args.push(second);
        }
        Ok(BindingJoin {
            live,
            first_args,
            second_args,
        })
    }

    /// What a merged binding is typed as where the two arms disagree.
    ///
    /// It used to be the *then* arm's type outright, and that is a wrong answer
    /// rather than an imprecision:
    ///
    /// `let f: Mapper = (v) => v + k; if (pick) { f = (v) => v * k; } f(5)`
    ///
    /// Two arrows are two closure classes, siblings with no relation. Typing
    /// the merge as one of them tells every later pass that the value *is* that
    /// class -- so `devirtualize_closures` turns the call into a direct call to
    /// that arm's body, reachability then finds nothing calling the other, and
    /// the other body is **deleted**. The program answers 15 where node answers
    /// 8, on both pointer backends, because there is only one body left to
    /// call. The JVM lane could not compile it at all, and that is how it was
    /// found: an upcast is a pointer on two lanes and a checked store on the
    /// third.
    ///
    /// So the merge takes the binding's *declared* type -- `Mapper`, whose
    /// layout every closure of that signature is given as a base by
    /// `relate_closures_to_signatures`. The call is then a dispatch through the
    /// slot, which is what "call this closure, whichever it is" means, and both
    /// bodies stay reachable.
    ///
    /// Where there is no declared object type to take, this keeps the old
    /// answer rather than refusing. Merges whose arms disagree are common --
    /// dozens across five `runtime/node` modules, mostly two object types or an
    /// erased value against a concrete one -- and making every one of them
    /// honest means inserting coercions on the edges, which is a larger change
    /// than this and is not what makes the program above wrong.
    ///
    /// **An unannotated `let` has no declared type to take**, and taking
    /// either arm's type for it is the wrong answer this doc opens with, met
    /// without a closure: `let x; if (big) x = new Square(n); else x =
    /// shapeOf(n); x.area()` typed the merge `Square` and called
    /// `Square#area` for a `Circle`. Its storage
    /// ([`Self::evolving_storage`]) is what every write is coerced to, so its
    /// arms agree wherever it has one. Without one -- a write no read sees
    /// can keep a storage from being every write (`x = 1` after the last
    /// read of a `Shape`) -- the merge is the class one arm's object extends
    /// the other's to ([`Self::upcast_join`]), whichever arm brings it; where
    /// the arms are no such pair there is no type the merge could be, and it
    /// is refused by name. A name bound to its cell brings the one cell
    /// pointer down both arms, and is equal above.
    pub(super) fn merged_type(
        &mut self,
        id: NodeId,
        symbol: u32,
        from_then: ValueId,
        from_else: ValueId,
    ) -> Result<HirType, Diagnostic> {
        let then_ty = self.values[from_then.0 as usize].ty.clone();
        let else_ty = self.values[from_else.0 as usize].ty.clone();
        if then_ty == else_ty {
            return Ok(then_ty);
        }
        if let Some(storage) = self.javascript_binding_storage(symbol) {
            return Ok(storage);
        }
        if self.is_evolving(symbol) {
            return match self.evolving_storage(symbol) {
                Some(_) => self.carried_type(id, symbol, then_ty),
                None => self
                    .upcast_join(&then_ty, &else_ty)
                    .ok_or_else(|| self.refuse_an_unstored_join(id, &then_ty, &else_ty)),
            };
        }
        Ok(self.declared_merge(id, symbol, then_ty, &else_ty))
    }

    /// The type a loop header's or a `switch` clause's parameter for `symbol`
    /// takes, given the type of the value entering it.
    ///
    /// An evolving local's storage, where it has one: a write is coerced to
    /// it, and a coercion that is an upcast can leave the value typed as what
    /// was written (`x = new Square(n)` into a `Shape`), so the edges into a
    /// join can carry subtypes of it and only the storage is every one of
    /// them. A name bound to its cell carries the cell, whatever the cell
    /// holds.
    ///
    /// An object's exact class holds past the join only where every value that
    /// reaches it has that class: the entering one, and each the construct
    /// writes ([`Self::writes_only`]). A loop that only ever rebuilds a
    /// `Square` keeps it, and its direct calls with it. Otherwise the join is
    /// at the type the binding is declared with ([`Self::declared_object`]),
    /// for the reason [`Self::merged_type`] opens with. `let s: Shape = new
    /// Square(n); for (...) s = new Circle(n)` typed the header by the entering
    /// edge alone, and called `Square#area` on the circle; two closure literals
    /// called the first one's body on the second one's captures.
    ///
    /// Anything else is the entering edge's own type; for an evolving local
    /// without a storage, the edges that reach the join later are held to it
    /// once the construct is lowered ([`Self::refuse_disagreeing_edges`]).
    pub(super) fn carried_type(
        &mut self,
        id: NodeId,
        symbol: u32,
        edge: HirType,
    ) -> Result<HirType, Diagnostic> {
        if self.cell_of(symbol).is_some() {
            return Ok(edge);
        }
        if let Some(storage) = self
            .walk_var_storage(symbol)
            .or_else(|| self.javascript_binding_storage(symbol))
            .or_else(|| self.evolving_storage(symbol))
        {
            if let HirType::Managed(ManagedType::Object(at)) = storage {
                self.layout_of(id, at)?;
            }
            return Ok(storage);
        }
        if !matches!(edge, HirType::Managed(ManagedType::Object(_))) || self.is_evolving(symbol) {
            return Ok(edge);
        }
        match self.declared_object(id, symbol) {
            Some(declared) if declared != edge && !self.writes_only(id, symbol, &edge) => {
                Ok(declared)
            }
            _ => Ok(edge),
        }
    }

    /// Whether every value the loop, `switch` or labelled statement at `root`
    /// writes to `symbol` is of type `held`, by the checker's type of what is
    /// written.
    ///
    /// Asked before the construct is lowered, since its body's calls are chosen
    /// by the type of the name they go through. A write whose value has no node
    /// of its own (a pattern's, a loop head's) answers no, and so does finding
    /// no write: the one that made the name carried is then somewhere this does
    /// not look, as a named callback's is.
    fn writes_only(&self, root: NodeId, symbol: u32, held: &HirType) -> bool {
        let mut found = false;
        let mut pending = vec![root];
        while let Some(node) = pending.pop() {
            pending.extend(&self.node(node).children);
            let loop_target = matches!(
                self.kind_of(node),
                Some(syntax::FOR_OF_STATEMENT | syntax::FOR_IN_STATEMENT)
            )
            .then(|| {
                self.children(node)
                    .into_iter()
                    .find(|part| self.kind_of(*part) != Some(syntax::AWAIT_KEYWORD))
            })
            .flatten();
            let Some(target) = self.written_target(node).or(loop_target) else {
                continue;
            };
            let mut names = Vec::new();
            self.target_names(target, &mut names);
            if !names.contains(&symbol) {
                continue;
            }
            found = true;
            let written = self
                .assigned_value(target)
                .filter(|_| {
                    self.kind_of(self.through_parentheses(target)) == Some(syntax::IDENTIFIER)
                })
                .and_then(|value| self.type_of(value));
            if written.as_ref() != Some(held) {
                return false;
            }
        }
        found
    }

    /// Refuse the loop or `switch` at `id` if an edge into one of `joins`
    /// brings an evolving local without a storage in a representation its
    /// parameter does not hold: neither the parameter's own nor an object of
    /// a class extending the parameter's ([`Self::upcast_join`]).
    ///
    /// Such a parameter took the entering value's type ([`Self::carried_type`]),
    /// and only the edges themselves say what the body wrote: `x = x + 1` in a
    /// loop brings a number back to a number, and `x = "dead"` after the loop
    /// reaches no join at all. So the check is over the edges, once every one
    /// of them exists -- each join block's parameters are the carried names, in
    /// order -- and not over the writes, a dead one of which would refuse a
    /// program whose every edge agrees.
    pub(super) fn refuse_disagreeing_edges(
        &self,
        id: NodeId,
        carried: &[u32],
        joins: &[BlockId],
    ) -> Result<(), Diagnostic> {
        let watched: Vec<usize> = (0..carried.len())
            .filter(|at| self.joins_without_storage(carried[*at]))
            .collect();
        if watched.is_empty() {
            return Ok(());
        }
        for block in &self.blocks {
            let edges: Vec<(BlockId, &[ValueId])> = match &block.terminator {
                Some(Terminator::Jump { target, args }) => vec![(*target, args)],
                Some(Terminator::Branch {
                    then_target,
                    then_args,
                    else_target,
                    else_args,
                    ..
                }) => vec![(*then_target, then_args), (*else_target, else_args)],
                _ => Vec::new(),
            };
            for (target, args) in edges {
                if !joins.contains(&target) {
                    continue;
                }
                let params = &self.blocks[target.0 as usize].params;
                for at in &watched {
                    let (Some(arg), Some(param)) = (args.get(*at), params.get(*at)) else {
                        continue;
                    };
                    let brought = &self.values[arg.0 as usize].ty;
                    let held = &self.values[param.0 as usize].ty;
                    if self.upcast_join(brought, held).as_ref() != Some(held) {
                        return Err(self.refuse_an_unstored_join(id, held, brought));
                    }
                }
            }
        }
        Ok(())
    }

    /// The one representation two edges of a join can both arrive in without
    /// a conversion: either, where they are the same, and the base class's
    /// where one object's class extends the other's.
    ///
    /// Base-first layout makes a pointer to a `Square` a pointer to its
    /// `Shape` at the same address, so a `Shape` parameter takes it as it is
    /// -- the verifier accepts that edge and the emitter casts it -- and a
    /// call on the parameter dispatches. Taking the subclass instead is the
    /// wrong answer [`Self::merged_type`] opens with. Only the `extends`
    /// chain: an interface a class implements is a structural target, whose
    /// fields need not sit where the class's do.
    pub(super) fn upcast_join(&self, one: &HirType, other: &HirType) -> Option<HirType> {
        if one == other {
            return Some(one.clone());
        }
        let (
            HirType::Managed(ManagedType::Object(left)),
            HirType::Managed(ManagedType::Object(right)),
        ) = (one, other)
        else {
            return None;
        };
        if self.extends(*left, *right) {
            Some(other.clone())
        } else if self.extends(*right, *left) {
            Some(one.clone())
        } else {
            None
        }
    }

    /// Refuse a join of an evolving local without a storage whose edges carry
    /// two representations: see [`Self::merged_type`] and
    /// [`Self::refuse_disagreeing_edges`].
    pub(super) fn refuse_an_unstored_join(
        &self,
        id: NodeId,
        one: &HirType,
        other: &HirType,
    ) -> Diagnostic {
        self.unsupported(
            id,
            &format!(
                "an unannotated `let` whose paths join holding {} and {}, which no one storage holds",
                named_representation(one),
                named_representation(other)
            ),
        )
    }

    fn declared_merge(
        &mut self,
        id: NodeId,
        symbol: u32,
        then_ty: HirType,
        else_ty: &HirType,
    ) -> HirType {
        // Only where both arms are objects, which is where a sibling pair can
        // masquerade as one class. An erased arm is already the top and needs
        // no help; a numeric pair is a width question this does not answer.
        if !matches!(
            (&then_ty, else_ty),
            (
                HirType::Managed(ManagedType::Object(_)),
                HirType::Managed(ManagedType::Object(_))
            )
        ) {
            return then_ty;
        }
        // Whenever it resolves, not only when it differs from both arms. An
        // `else if` nests a merge inside a merge, so the outer one sees the
        // inner merge's parameter -- already the declared type -- on one side
        // and a concrete closure on the other. Treating "equals one arm" as
        // "nothing to do" then took the *other* arm's concrete type and put the
        // bug back one level out: `threeWays` answered as though the first
        // branch had been taken, whichever it was.
        self.declared_object(id, symbol).unwrap_or(then_ty)
    }

    /// The object type `symbol`'s binding is declared with, where it has one a
    /// value can be held at: what every value the name is given is one of, so
    /// what a join of them is typed as.
    ///
    /// The type has to have a layout, because a join is the *first* place this
    /// one is used as a value: a signature is written on a declaration and
    /// never allocated, so nothing else would ask for one, and a backend handed
    /// a type id with no layout declines the whole function.
    pub(super) fn declared_object(&mut self, id: NodeId, symbol: u32) -> Option<HirType> {
        // From the binding's *declaration node* rather than from
        // `SymbolRecord::ty`, which the checker leaves empty for an ordinary
        // local. `let f: Mapper = ...` writes the type on the declaration, and
        // that node is what `declarations` points at.
        let record = self.snapshot.symbols.get(symbol as usize)?;
        let ty = record.ty.or_else(|| {
            let declaration = record.declarations.first()?;
            self.snapshot.node_types.get(declaration).copied()
        })?;
        let declared = self.represent(ty)?;
        let HirType::Managed(ManagedType::Object(at)) = declared else {
            return None;
        };
        self.layout_of(id, at).is_ok().then_some(declared)
    }

    /// `first || second`, or `first && second`, over two booleans.
    ///
    /// A branch and **not** [`BinOp::BitOr`](crate::hir::BinOp::BitOr). Every backend routes the bitwise
    /// operators through `ToInt32` -- C casts both operands, the JVM narrows
    /// them with `d2i` -- because the language only ever produces one on
    /// numbers: TypeScript rejects `a | b` on two `boolean`s, so no program has
    /// ever put a bool on either side of one. Making this the first place would
    /// rest on three separate backends happening to do the right thing with an
    /// operand shape none of them was written for, and would fail silently in
    /// whichever one did not.
    ///
    /// Both operands are built before the branch rather than the second one
    /// inside it, which gives up the short circuit and buys the thing that
    /// matters here: every test this joins is `NTS_READS_ONLY`, allocates
    /// nothing and cannot throw, so *where* it runs is not observable -- and a
    /// value defined in the block that dominates both arms reaches them with no
    /// block parameter to carry it.
    pub(super) fn bool_join(
        &mut self,
        first: ValueId,
        second: ValueId,
        or: bool,
        origin: &Origin,
    ) -> ValueId {
        let taken = self.new_block();
        let other = self.new_block();
        let merge = self.new_block();
        self.terminate(Terminator::Branch {
            cond: first,
            then_target: if or { taken } else { other },
            then_args: Vec::new(),
            else_target: if or { other } else { taken },
            else_args: Vec::new(),
        });
        let answer = self.push_block_param(merge, HirType::Bool, origin.clone());
        // The arm the first operand settles on its own: `true` for `||` and
        // `false` for `&&`.
        self.switch_to(taken);
        let settled = self.push(OpKind::ConstBool(or), HirType::Bool, origin.clone());
        self.terminate(Terminator::Jump {
            target: merge,
            args: vec![settled],
        });
        self.switch_to(other);
        self.terminate(Terminator::Jump {
            target: merge,
            args: vec![second],
        });
        self.switch_to(merge);
        answer
    }

    /// `if (c) { .. } else { .. }`.
    ///
    /// # The merge is where the arms have to agree
    ///
    /// Each arm may leave a different value in the same name. After the `if`,
    /// which one is live depends on the edge taken — which is precisely what a
    /// block parameter is for, and the same mechanism a loop header uses.
    ///
    /// Without it, the name keeps whatever value the last-lowered arm produced,
    /// defined in a block the merge does not dominate. That is invalid SSA. It
    /// also *compiles*, to code that reads a variable the other path never wrote,
    /// which is why the verifier exists rather than a code review.
    ///
    /// Only names the arms disagree about become parameters. One they agree on is
    /// already defined before the branch — two arms cannot produce the same
    /// [`ValueId`] otherwise — so it dominates the merge, and a parameter for it
    /// would be a copy carrying no information.
    /// Whether this condition is decided before the program runs.
    ///
    /// Read off the **checker's** type and nothing else: `const x = false` has
    /// type `false`, `if (false)` has type `false`, and an import of either
    /// carries it across the module boundary. So the folding is already done and
    /// this reads the answer.
    ///
    /// **`const x: boolean = false` answers `None`, and that is not a gap this
    /// can close.** The annotation widens the type deliberately, so the checker
    /// says `boolean` and the initialiser is the only remaining evidence.
    /// Reading it would mean re-deciding a question the checker answered -- a
    /// second derivation of "what is this constant", and the one place the two
    /// could disagree is a program whose author widened the type *because* they
    /// intend to change the value.
    pub(super) fn statically_decided(&self, condition: NodeId) -> Option<bool> {
        self.decided_value(condition, false)
    }

    /// The result on normal completion, for callers that retain the
    /// condition's evaluation if it can raise.
    pub(super) fn decided_condition_value(&self, condition: NodeId) -> Option<bool> {
        self.decided_value(condition, true)
    }

    /// The value a condition is decided to have, reading only the operands the
    /// decision actually depends on.
    ///
    /// **Short-circuiting is what makes this more than a tidy-up.** The guard below
    /// declines a condition that reads a mutable binding, because the checker's
    /// narrowed literal type is stale for one a closure assigns. Applied to the
    /// *whole* condition it is too blunt for the commonest real shape:
    ///
    /// ```ts
    /// if (isDevelopment && !hasLoggedError) { ... }
    /// ```
    ///
    /// where `isDevelopment` is a `const` the checker decided is `false` and
    /// `hasLoggedError` is a module-scope `let`. `false && x` is decided **without
    /// evaluating `x`**, so whether `x` is mutable cannot matter -- and declining
    /// here left the dead branch lowered and refusing. The React lane sampled the
    /// ten roots this guard cost them and **seven were this shape**.
    ///
    /// So each operator asks only what it needs: `a && b` is `false` when `a` is,
    /// whatever `b` says; `a || b` is `true` when `a` is; and only when the first
    /// operand does not decide it does the second get asked. A mutable read in an
    /// operand the decision never reaches is irrelevant by the language's own
    /// evaluation order, which is why this fails safe -- it needs no enumeration of
    /// assignment forms, because the operand it ignores is one nothing evaluates.
    ///
    /// `hasLoggedError && ...` on its own still declines, which is the case the
    /// guard exists for.
    fn decided_value(&self, condition: NodeId, keeps_effects: bool) -> Option<bool> {
        if self.condition_observes_index(condition) {
            return None;
        }
        decided_boolean(self.snapshot, condition, |leaf| {
            self.decided_typeof(leaf)
                .or_else(|| self.the_checker_decided(leaf, keeps_effects))
        })
    }

    /// `typeof value === "number"`, where this copy re-typed `value` to the one
    /// member of its union its callers pass (`union_member_retype`) and nothing
    /// assigns it: the member decides the test, and the other members'
    /// branches are dead here.
    fn decided_typeof(&self, condition: NodeId) -> Option<bool> {
        if self.retyped_symbols.is_empty()
            || self.kind_of(condition) != Some(syntax::BINARY_EXPRESSION)
        {
            return None;
        }
        let children = self.children(condition);
        let [left, operator, right] = children.as_slice() else {
            return None;
        };
        let equal = match self.kind_of(*operator)? {
            syntax::EQUALS_EQUALS_EQUALS_TOKEN | syntax::EQUALS_EQUALS_TOKEN => true,
            syntax::EXCLAMATION_EQUALS_EQUALS_TOKEN | syntax::EXCLAMATION_EQUALS_TOKEN => false,
            _ => return None,
        };
        let (left, right) = (
            self.through_parentheses(*left),
            self.through_parentheses(*right),
        );
        let (tested, tag) = if self.kind_of(left) == Some(syntax::TYPE_OF_EXPRESSION) {
            (left, right)
        } else {
            (right, left)
        };
        if self.kind_of(tested) != Some(syntax::TYPE_OF_EXPRESSION) {
            return None;
        }
        let tag = self
            .snapshot
            .node_types
            .get(&tag)
            .and_then(|ty| self.snapshot.types.get(ty.0 as usize))
            .and_then(|record| match &record.kind {
                TypeKind::Literal(LiteralValue::String(text)) => text.as_utf8(),
                _ => None,
            })?;
        let operand = self.through_parentheses(*self.children(tested).first()?);
        if self.kind_of(operand) != Some(syntax::IDENTIFIER) {
            return None;
        }
        let symbol = self.node(operand).symbol?.0;
        if !self.member_retyped.contains(&symbol) {
            return None;
        }
        let member = self.retyped_symbols.get(&symbol)?;
        let parameter = self
            .snapshot
            .symbols
            .get(symbol as usize)?
            .declarations
            .iter()
            .copied()
            .find(|at| self.kind_of(*at) == Some(syntax::PARAMETER))?;
        let mut function = self.node(parameter).parent?;
        while self.kind_of(function).is_none() {
            function = self.node(function).parent?;
        }
        let mut assigned = Vec::new();
        self.assigned_symbols(function, &mut assigned);
        if assigned.contains(&symbol) {
            return None;
        }
        Some((self.spelling_for(member)? == tag) == equal)
    }

    /// The checker's literal answer for a condition, where the condition reads
    /// nothing that can change under it.
    fn the_checker_decided(&self, condition: NodeId, keeps_effects: bool) -> Option<bool> {
        if !keeps_effects && self.initialization.can_raise_at(condition) {
            return None;
        }
        checked_boolean(self.snapshot, condition)
    }

    /// Whether skipping this statement would lose a binding that outlives it.
    ///
    /// `var` hoists to the function and a nested `function` declaration is a
    /// hoisted binding, so either one inside a dead branch is still a name the
    /// code after the `if` can read. Folding the branch away would leave that
    /// name undeclared -- a refusal rather than a wrong answer, and a refusal
    /// pointing at the use rather than at the fold.
    ///
    /// A whole-subtree walk, because the declaration may be nested in a block.
    ///
    /// **I could not produce a program that reaches this, and that is worth
    /// writing down rather than leaving it to read as protection.** Under
    /// `strict` -- which `tsconfig.fixtures.json` sets and every program here
    /// inherits -- TypeScript rejects both shapes on its own: a `var` assigned
    /// only in a dead branch is "used before being assigned", and a `function`
    /// declaration in a block is block-scoped, so calling it outside is an error
    /// before this compiler sees the file. It stays because what it guards is a
    /// *language* rule and not a tsconfig setting: a project without `strict`
    /// can write either, and the cost of the guard is one subtree walk per
    /// folded branch.
    pub(super) fn hoists_out_of(&self, at: NodeId) -> bool {
        hoists_out_of(self.snapshot, at)
    }

    pub(super) fn lower_branching_value(
        &mut self,
        id: NodeId,
        condition: ValueId,
        then_branch: Branch,
        else_branch: Branch,
    ) -> Result<ValueId, Diagnostic> {
        let ty = self.branch_value_type(id)?;
        let value = self.lower_branching_value_at(id, ty, condition, then_branch, else_branch)?;
        self.take_answer(id, value)
    }

    /// The value of the one arm of the operator at `id` that runs, as the
    /// whole of it is held.
    fn the_only_arm(
        &mut self,
        id: NodeId,
        arm: NodeId,
        value: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let Some(stored) = self.answered_type(id) else {
            return Ok(value);
        };
        let value = self.coerce_from(value, &stored, id, arm)?;
        self.take_answer(id, value)
    }

    fn branch_value_type(&mut self, id: NodeId) -> Result<HirType, Diagnostic> {
        // A merge's parameter is a slot: both arms have to arrive at one width.
        // `c ? null : null` has none, for the reason [`Self::holds_only_absences`]
        // carries, and `Erased` is the representation that holds the one value
        // such a merge can carry.
        let ty = match self.snapshot.node_types.get(&id).copied() {
            Some(ty) if self.holds_only_absences(ty) => HirType::Erased,
            _ if let Some(stored) = self.answered_type(id) => stored,
            _ => self
                .type_of(id)
                .ok_or_else(|| self.unrepresentable(id, "a conditional"))?,
        };
        let ty = self.objects_where_they_go(id, ty);
        Ok(self.instead_of_an_unchosen_collection(id, ty))
    }

    /// The interface a choice between objects goes to, where it is what they
    /// have in common: `n ? { show: () => "own" } : new T(n)` returned as a
    /// `Shown`. Each arm becomes a `Shown` on its own. Held as an erased value
    /// between, it could not become one again.
    ///
    /// A choice between literals has a type of its own, the literals', but each
    /// is built at the interface it goes to, so the choice is one too. A choice
    /// between objects of one class stays that class.
    ///
    /// Only where the interface reads each object right. One that keeps a field
    /// elsewhere stays erased, which finds the field by the object.
    fn objects_where_they_go(&mut self, id: NodeId, ty: HirType) -> HirType {
        let chosen = match &ty {
            HirType::Erased => None,
            HirType::Managed(ManagedType::Object(object)) => Some(*object),
            _ => return ty,
        };
        let Some(wanted) = self.contextual_destination(id) else {
            return ty;
        };
        let HirType::Managed(ManagedType::Object(face)) = wanted else {
            return ty;
        };
        if chosen == Some(face) || !self.hierarchy.is_field_face(face) {
            return ty;
        }
        let parts = self
            .snapshot
            .node_types
            .get(&id)
            .map(|whole| self.parts_of(*whole));
        if parts.is_none_or(|parts| parts.null && parts.undefined) {
            return ty;
        }
        let mut arms = Vec::new();
        self.values_chosen_between(id, &mut arms);
        let is_a_literal =
            |arm: &NodeId| self.kind_of(*arm) == Some(syntax::OBJECT_LITERAL_EXPRESSION);
        if chosen.is_some() && !arms.iter().any(is_a_literal) {
            return ty;
        }
        let mut objects = Vec::new();
        for arm in arms {
            if !self.objects_of_an_arm(arm, &mut objects) {
                return ty;
            }
        }
        let carried = !objects.is_empty()
            && objects
                .into_iter()
                .all(|object| self.is_read_right_as(id, object, face));
        if carried { wanted } else { ty }
    }

    /// The expressions one of which is the value of `id`, through every
    /// operator that hands an operand on.
    fn values_chosen_between(&self, id: NodeId, into: &mut Vec<NodeId>) {
        if self.kind_of(id) == Some(syntax::CONDITIONAL_EXPRESSION)
            && let Some([_, _, Some(yes), _, Some(no)]) = self.child_slots::<5>(id)
        {
            self.values_chosen_between(yes, into);
            self.values_chosen_between(no, into);
            return;
        }
        let parts = self.children(id);
        match (self.kind_of(id), parts.as_slice()) {
            (
                Some(syntax::PARENTHESIZED_EXPRESSION | syntax::SATISFIES_EXPRESSION),
                [inner, ..],
            ) => self.values_chosen_between(*inner, into),
            (Some(syntax::BINARY_EXPRESSION), [left, operator, right]) => {
                match self.kind_of(*operator) {
                    Some(syntax::COMMA_TOKEN) => {}
                    Some(
                        syntax::BAR_BAR_TOKEN
                        | syntax::AMPERSAND_AMPERSAND_TOKEN
                        | syntax::QUESTION_QUESTION_TOKEN,
                    ) => self.values_chosen_between(*left, into),
                    _ => return into.push(id),
                }
                self.values_chosen_between(*right, into);
            }
            _ => into.push(id),
        }
    }

    /// Adds the types of the objects `arm` can be, and answers whether it can
    /// be nothing else but absent.
    fn objects_of_an_arm(&mut self, arm: NodeId, into: &mut Vec<TypeId>) -> bool {
        if self.kind_of(arm) == Some(syntax::OBJECT_LITERAL_EXPRESSION)
            && let Some(built) = self.literal_context_type(arm)
        {
            let HirType::Managed(ManagedType::Object(object)) = built else {
                return false;
            };
            into.push(object);
            return true;
        }
        if self.is_a_written_absence(arm) {
            return true;
        }
        let Some(&ty) = self.snapshot.node_types.get(&arm) else {
            return false;
        };
        self.parts_of(ty).present.iter().all(|part| {
            let Some(HirType::Managed(ManagedType::Object(object))) = self.represent(*part) else {
                return false;
            };
            into.push(object);
            true
        })
    }

    /// The collection `id` is, where its type is [`an_unchosen_collection`]
    /// only because a library overload answered for it: the collection where
    /// it goes, if that one [`chooses`] something.
    ///
    /// One rule at every place such a type arrives: the allocation itself
    /// (`new Array(n)` in [`Self::allocated_array_type`], `new Map()` and
    /// `new Set()` in [`Self::lower_new`]), the choice an allocation is an arm
    /// of, and what that choice tells its arms
    /// ([`Self::what_the_whole_expression_is`]), so all of them agree.
    ///
    /// `size === 0 ? null : new Array(size)` is typed `any[]`: the `null` is
    /// absorbed and `new Array`'s declared `any[]` is what is left, which is the
    /// library's overload and nothing the program chose. Where the choice is
    /// stored into a typed array -- a `Vector<E>`'s `E[] | null` storage -- that
    /// array is what the choice is. `seed ? undefined : new Map()` returned as
    /// a `Map<string, number> | undefined` is the same with the zero-argument
    /// `new (): Map<any, any>`, and Wasm, which builds a table's storage from
    /// its type, declined the erased one handed to the typed return.
    ///
    /// Where the expression is first, then past any choice that passes it on.
    /// Only from an unchosen collection to a chosen one of the same kind: a
    /// `const m = new Map()` with nothing around it keeps `Map<any, any>`, and
    /// an arm that really is erased then fails the width check and is refused,
    /// never reinterpreted.
    pub(super) fn instead_of_an_unchosen_collection(&self, id: NodeId, ty: HirType) -> HirType {
        if !an_unchosen_collection(&ty) {
            return ty;
        }
        let destination = self.past_the_choices(id);
        self.contextual_type(id, 0)
            .filter(|wanted| chooses(&ty, wanted))
            .or_else(|| {
                (destination != id)
                    .then(|| self.contextual_type(destination, 0))
                    .flatten()
                    .filter(|wanted| chooses(&ty, wanted))
            })
            .unwrap_or(ty)
    }

    /// The same, at a type the caller supplies rather than the node's own.
    ///
    /// A conditional written in the source has a type the checker gave it, and
    /// [`Self::lower_branching_value`] reads it off the node. A branch this
    /// compiler *synthesises* has no such node: `defaulted_array_element` builds
    /// one whose arms are an element read and `undefined`, and its merge is
    /// erased whatever the node it is anchored to happens to be.
    ///
    /// Anchoring it to a node with the wrong type would have merged two erased
    /// values into a concrete parameter, which is the shape the arm-reconciling
    /// below exists to catch in the other direction.
    pub(super) fn lower_branching_value_at(
        &mut self,
        id: NodeId,
        ty: HirType,
        condition: ValueId,
        then_branch: Branch,
        else_branch: Branch,
    ) -> Result<ValueId, Diagnostic> {
        let then_block = self.new_block();
        let else_block = self.new_block();
        self.branch_empty(condition, then_block, else_block);
        self.lower_value_arms_at(
            id,
            ty,
            (then_block, then_branch),
            (else_block, else_branch),
            Some(condition),
        )
    }

    pub(super) fn lower_value_arms(
        &mut self,
        id: NodeId,
        ty: Option<HirType>,
        first: (BlockId, Branch),
        second: (BlockId, Branch),
    ) -> Result<ValueId, Diagnostic> {
        let ty = match ty {
            Some(ty) => ty,
            None => self.branch_value_type(id)?,
        };
        self.lower_value_arms_at(id, ty, first, second, None)
    }

    fn lower_value_arms_at(
        &mut self,
        id: NodeId,
        ty: HirType,
        (then_block, then_branch): (BlockId, Branch),
        (else_block, else_branch): (BlockId, Branch),
        condition: Option<ValueId>,
    ) -> Result<ValueId, Diagnostic> {
        // The node each arm's *value* came from, where there is one. A merge's
        // own node carries the whole expression's type, which for an optional
        // chain is `T | null | undefined` -- both absences at once, and so no
        // answer about which a null pointer means. See `coerce_from`.
        let arm_node = |branch: &Branch| match branch {
            Branch::Expression(at) | Branch::Assigned(at, _) | Branch::Kept(at, _) => Some(*at),
            _ => None,
        };
        let (then_node, else_node) = (arm_node(&then_branch), arm_node(&else_branch));
        let absent_edge = condition.and_then(|cond| self.absent_edge(cond));
        // Whether each arm *is* the short-circuit's `undefined`, which the other
        // arm's absence has to set aside.
        let then_absent = matches!(then_branch, Branch::Absent | Branch::AbsentAt(_));
        let else_absent = matches!(else_branch, Branch::Absent | Branch::AbsentAt(_));
        let origin = self.origin(id);
        let entry = self.bindings.clone();
        self.switch_to(then_block);
        let then_value = self.evaluate(id, then_branch)?;
        let then_tail = self.current;
        let then_bindings = std::mem::replace(&mut self.bindings, entry.clone());

        self.switch_to(else_block);
        let else_value = self.evaluate(id, else_branch)?;
        let else_tail = self.current;
        let else_bindings = std::mem::replace(&mut self.bindings, entry.clone());

        // The two arms have to agree about representation, since one parameter
        // receives both -- and they are made to agree rather than assumed to.
        //
        // The assumption held while a union had no representation: `number |
        // string` was not lowerable, so a conditional that produced one was
        // refused before reaching here. Now it is an erased value, and
        // `n > 0 ? n : undefined` has a `double` on one arm and a tagged value
        // on the other. The join took the erased type and the first arm passed
        // the double straight through, which the C compiler reported as
        // assigning a `double` to an `NtsValue` -- with no source location and
        // nothing naming the join.
        // **Where both arms already agree on a concrete representation, that is
        // the merge type — whatever the checker called the conditional.**
        //
        //     interface Box { items?: number[] }
        //     const b: Box = cond ? { items: [1, 2] } : {};
        //
        // is a union of two literal shapes, so the checker's type erases, and
        // the erased value then met the declaration: `an erased value where a
        // concrete representation is wanted`. But both arms were lowered
        // *expecting* `Box` — every literal in this compiler now asks the slot —
        // so both are already a `Box` by the time they arrive here, and erasing
        // them to merge and unerasing to store is work to undo work.
        //
        // **Asked of the arms rather than of the slot**, which is the whole
        // correction: a first version took `expecting` when the checker's type
        // erased, and that is wrong for `h.fn?.(n)`, whose union contains a
        // genuine *absence*. The slot there is a number and the value may be
        // `undefined`; what resolves it is the `??` after it, not the slot. The
        // arms are the evidence and they disagree, so it stays erased.
        //
        // Only when the checker said `Erased`, so nothing that already lowered
        // can change.
        let ty = match (
            &ty,
            &self.values[then_value.0 as usize].ty,
            &self.values[else_value.0 as usize].ty,
        ) {
            (HirType::Erased, from_then, from_else)
                if from_then == from_else
                    && *from_then != HirType::Erased
                    && !self.choice_needs_both_absences(id) =>
            {
                from_then.clone()
            }
            _ => ty,
        };
        let ty = self.kept_tag_of_a_chain(
            id,
            ty,
            [(then_value, then_absent), (else_value, else_absent)],
        );
        let merge = self.new_block();
        // A conditional whose arms are two closures has the *signature* as its
        // type, which is the right answer and the one nothing else
        // materialises: a signature is written on a declaration and never
        // allocated, so this merge is the first place it is used as a value.
        //
        // **Through containers, not only at the top level.** This tested
        // `Managed(Object(_))` and nothing else, so an *array* of signatures
        // went unlaid: `cond ? [() => n] : []` merges at
        // `managed<[managed<obj#9>]>` while both arms built `obj#5`, two type
        // ids for one function type, and only the arms' one had a layout. The
        // C emitter then said `NTS2006 an object type with no layout: type 9`
        // -- a message about a type rather than about a line, from the backend,
        // on a program the lowering reported as clean.
        //
        // `materialize` is the walk that already answers this for an array's
        // element, a map's value and a set's member, and it is the same
        // question here one level in. `collect_layouts` merges the two by
        // shape once both exist.
        let _ = self.materialize(id, &ty);
        // **A `Void` conditional has no value to merge.** `x?.m()` for a `void`
        // `m` is `undefined | void`, one absence written twice, which represents
        // as `Void` -- and the C backend declares no variable for a value of
        // that type, so a block parameter carrying one is assigned from both
        // arms and read in the merge as an identifier nothing declared. Seven
        // `use of undeclared identifier` errors in one example, which is how
        // this was found: the change that gave the union a representation made
        // the compiler accept an expression it could not emit.
        //
        // The arms are still evaluated -- the call is the point of the
        // expression -- and only the *value* is dropped. What the expression
        // yields is `undefined`, which is what a `void` call yields anyway, so
        // it is materialized in the merge block rather than carried into it.
        let carries_a_value = !matches!(ty, HirType::Void);
        let merged_value =
            carries_a_value.then(|| self.push_block_param(merge, ty.clone(), origin.clone()));

        let joined =
            self.join_bindings(id, merge, &origin, entry, &then_bindings, &else_bindings)?;

        self.switch_to(then_tail);
        let mut args = Vec::new();
        if carries_a_value {
            // From the **arm's** node, not the merge's: see `coerce_from`.
            let source = then_node.unwrap_or(id);
            let then_value = self.value_on_join_edge(
                id,
                source,
                then_value,
                &ty,
                absent_edge == Some((then_value, true)),
            );
            args.push(self.coerce_arm(then_value, &ty, id, source, else_absent)?);
        }
        args.extend(joined.first_args);
        self.terminate(Terminator::Jump {
            target: merge,
            args,
        });

        self.switch_to(else_tail);
        let mut args = Vec::new();
        if carries_a_value {
            let source = else_node.unwrap_or(id);
            let else_value = self.value_on_join_edge(
                id,
                source,
                else_value,
                &ty,
                absent_edge == Some((else_value, false)),
            );
            args.push(self.coerce_arm(else_value, &ty, id, source, then_absent)?);
        }
        args.extend(joined.second_args);
        self.terminate(Terminator::Jump {
            target: merge,
            args,
        });

        self.switch_to(merge);
        self.bindings = joined.live;
        Ok(match merged_value {
            Some(param) => param,
            None => self.push(OpKind::ConstUndefined, ty, origin),
        })
    }

    /// What a condition proves absent, and which edge proves it.
    fn absent_edge(&self, cond: ValueId) -> Option<(ValueId, bool)> {
        if let OpKind::Unary {
            op: UnOp::Truthy,
            operand,
        } = self.values[cond.0 as usize].kind
        {
            // A present object is truthy. A present string can be empty, and
            // a dynamic value can carry a falsy primitive.
            return matches!(&self.values[operand.0 as usize].ty, HirType::Managed(managed)
                if !matches!(managed, ManagedType::String | ManagedType::BoxedBigInt))
            .then_some((operand, false));
        }
        crate::hir::reference_presence::null_test(&self.values, cond)
    }

    /// A branch keeping the reference it just proved absent can produce that
    /// absence directly at the join's layout.
    fn value_on_join_edge(
        &mut self,
        id: NodeId,
        source: NodeId,
        value: ValueId,
        want: &HirType,
        absent: bool,
    ) -> ValueId {
        let have = &self.values[value.0 as usize].ty;
        if !absent || have == want || !want.is_managed() {
            return value;
        }
        let kind = match self.absence_at_excluding(source, have, false) {
            Absent::Null => OpKind::ConstNull,
            Absent::Undefined => OpKind::ConstUndefined,
            Absent::Impossible => return value,
        };
        self.push(kind, want.clone(), self.origin(id))
    }

    /// What the two arms of an optional chain meet at, where the chain is a
    /// guard's operand: `o?.signal != null`.
    ///
    /// The member read keeps its tag for the guard ([`Self::lower_tested`]), so
    /// the chain does, and its short circuit is `undefined` with one.
    fn kept_tag_of_a_chain(
        &mut self,
        id: NodeId,
        ty: HirType,
        arms: [(ValueId, bool); 2],
    ) -> HirType {
        if !arms.iter().any(|(value, _)| self.keeps_its_tag(id, *value)) {
            return ty;
        }
        for (value, _) in arms.into_iter().filter(|(_, absent)| *absent) {
            self.values[value.0 as usize].ty = HirType::Erased;
        }
        HirType::Erased
    }

    /// Produce a branch's value: either an expression to lower here, or one
    /// already computed before the branch.
    #[expect(clippy::too_many_lines, reason = "over 100 lines once formatted")]
    pub(super) fn evaluate(&mut self, id: NodeId, branch: Branch) -> Result<ValueId, Diagnostic> {
        match branch {
            Branch::CallableProjection(projection) => self.project_callable(id, projection),
            Branch::CallableSupplier(projection) => self.callable_supplier(id, &projection),
            Branch::Expression(node) => self.lower_expression(node),
            Branch::Truth(node) => self.lower_truth(node, node),
            Branch::Indexed(read, use_of_read) => self.observe_present_index(id, read, use_of_read),
            Branch::Value(value) | Branch::Kept(_, value) => Ok(value),
            Branch::ParameterDefault {
                call,
                default,
                callee,
                before,
                receiver,
            } => self.lower_parameter_default(call, default, callee, &before, receiver),
            Branch::Absent => {
                let ty = self
                    .type_of(id)
                    .ok_or_else(|| self.unrepresentable(id, "an optional access"))?;
                let origin = self.origin(id);
                Ok(self.push(OpKind::ConstUndefined, ty, origin))
            }
            Branch::AbsentAt(ty) => Ok(self.push(OpKind::ConstUndefined, ty, self.origin(id))),
            Branch::Invoke(callee, callee_node, present) => {
                // Here and not before the branch, for the reason above.
                let callee = match present {
                    Some(ty) => {
                        let origin = self.origin(callee_node);
                        self.push(OpKind::unerase(callee), ty, origin)
                    }
                    None => callee,
                };
                let arguments = self.arguments_of(id);
                let this = self.read_from.get(&callee_node).copied();
                self.call_through_closure(id, callee_node, callee, this, &arguments)
            }
            Branch::MethodOn(receiver, receiver_node, member, present) => {
                // Here and not before the branch, for the reason above.
                let receiver = match present {
                    Some(ty) => {
                        let origin = self.origin(receiver_node);
                        self.push(OpKind::unerase(receiver), ty, origin)
                    }
                    None => receiver,
                };
                let arguments = self.arguments_of(id);
                self.lower_method_on(id, receiver, receiver_node, member, &arguments, None)
            }
            Branch::Element(receiver, index, present) => {
                // Here and not before the branch, for the reason above.
                let receiver = match present {
                    Some(ty) => {
                        let origin = self.origin(index);
                        self.push(OpKind::unerase(receiver), ty, origin)
                    }
                    None => receiver,
                };
                self.element_on_present(id, receiver, index)
            }
            Branch::ArrayElement {
                array,
                index,
                ty,
                checked,
            } => {
                let origin = self.origin(id);
                Ok(self.push(
                    OpKind::ArrayGet {
                        array,
                        index,
                        checked,
                    },
                    ty,
                    origin,
                ))
            }
            Branch::Chain {
                link,
                receiver,
                present,
                rest,
            } => {
                let receiver = match present {
                    Some(ty) => {
                        let origin = self.origin(link);
                        self.push(OpKind::unerase(receiver), ty, origin)
                    }
                    None => receiver,
                };
                self.chain_present.insert(link, receiver);
                let value = self.chain_step(id, &rest);
                self.chain_present.remove(&link);
                value
            }
            Branch::Member(receiver, member, present) => {
                // Here and not before the branch. Reading the payload of a
                // value that may be absent is the thing the test exists to
                // prevent, and `evaluate` runs with the arm's block current.
                let receiver = match present {
                    Some(ty) => {
                        let origin = self.origin(member);
                        self.push(OpKind::unerase(receiver), ty, origin)
                    }
                    None => receiver,
                };
                let object = self.children(id).first().copied().unwrap_or(member);
                self.member_on_present(id, object, member, receiver)
            }
            // At the type the whole expression has, which is what `id` is.
            // Without this, `const chosen: number = limit || 1` handed a
            // `number` block parameter an erased value -- rejected by the
            // verifier, and before that check existed, by clang.
            Branch::Assigned(node, place) => {
                let value = self.lower_expression(node)?;
                // `write_place` coerces to what the slot holds; the value the
                // *expression* has is the one assigned, which the join then
                // coerces to the type of the whole thing. Those are the same
                // value at two representations, and conflating them would
                // store a `double` into an erased field.
                self.write_place(id, &place, value)?;
                Ok(value)
            }
            Branch::Present(value) => self.present_operand(id, value),
            Branch::Arrived {
                read,
                property,
                default,
            } => self.present_element(id, read, property, default),
            Branch::Unerased(value, ty) => {
                let origin = self.origin(id);
                Ok(self.push(OpKind::unerase(value), ty, origin))
            }
            Branch::ObjcGetter(receiver, object, property) => {
                self.send_objc_getter(id, object, &property, Some(receiver))
            }
        }
    }

    /// `c ? a : b`.
    pub(super) fn lower_conditional(&mut self, id: NodeId) -> Result<ValueId, Diagnostic> {
        // condition, `?`, whenTrue, `:`, whenFalse — the punctuation is made of
        // children too, so the slots come from the presence bitmask.
        let Some([Some(condition), _, Some(when_true), _, Some(when_false)]) =
            self.child_slots::<5>(id)
        else {
            return Err(self.unsupported(id, "a conditional of unexpected shape"));
        };
        // **A decided condition takes its arm, and the other is not lowered** --
        // [`Self::folded_branch`]'s rule for an `if`, and the same one
        // [`Self::lower_logical`] applies to a dead `&&` operand.
        //
        // This one is the load-bearing member of the three, and the measurement
        // that says so is a reverted commit. Folding `&&` alone turned
        //
        //     const createTask: (name: string) => Task | null =
        //       isDevelopment && typeof console.createTask === "function"
        //         ? (name) => console.createTask!(name)
        //         : (_name) => null;
        //
        // into `%0 = const false; br %0, b1, b2` with **both** arms still lowered,
        // both closures refused, and their values carried through block arguments
        // into a merge parameter -- which is the one thing
        // `excise_from_initializer` cannot cut, so module evaluation was dropped
        // *whole* rather than the binding cut. One statement left every
        // module-scope binding in the program unwritten, and 620 of the React
        // lane's cascades were one later module reading one of them.
        //
        // Folding here removes all three halves of that at once: the dead arm is
        // never lowered (so its `console` refusal never happens), there is no
        // branch and no block parameter (so the cut is narrow again), and the
        // `&&` fold becomes safe to keep.
        //
        // The condition is still lowered, for [`Self::lower_logical`]'s reason:
        // `f() ? a : b` where `f` returns `false` decides the arm and still makes
        // the call.
        if let Some(taken) = self.decided_condition_value(condition) {
            self.lower_expression(condition)?;
            let arm = if taken { when_true } else { when_false };
            return self.lower_decided_arm(id, arm);
        }
        let condition = self.lower_truth(id, condition)?;
        let then_branch = Branch::Expression(when_true);
        let else_branch = Branch::Expression(when_false);
        self.lower_branching_value(id, condition, then_branch, else_branch)
    }

    fn lower_decided_arm(&mut self, choice: NodeId, arm: NodeId) -> Result<ValueId, Diagnostic> {
        let value = self.lower_expression(arm)?;
        if self.answered_type(choice).is_some() {
            self.the_only_arm(choice, arm, value)
        } else if self.choice_needs_both_absences(choice) {
            // The chosen arm, not the whole choice, knows what its pointer means.
            self.coerce_from(value, &HirType::Erased, choice, arm)
        } else {
            Ok(value)
        }
    }

    /// Whether the arms of `choice` can each bring an absence of its own, which
    /// two null pointers of one representation would not tell apart: `c ? a :
    /// b`, and `a && b`, which is `a` where that is null.
    fn choice_needs_both_absences(&self, choice: NodeId) -> bool {
        let keeps_absences = self.kind_of(choice) == Some(syntax::CONDITIONAL_EXPRESSION)
            || matches!(self.children(choice)[..], [_, operator, _]
                if self.kind_of(operator) == Some(syntax::AMPERSAND_AMPERSAND_TOKEN));
        self.answered_type(choice) == Some(HirType::Erased)
            || keeps_absences
                && self.snapshot.node_types.get(&choice).is_some_and(|&ty| {
                    let parts = self.parts_of(ty);
                    parts.null && parts.undefined && self.represent(ty) == Some(HirType::Erased)
                })
    }

    /// `a ?? b` -- `a` unless `a` is absent.
    ///
    /// The same shape as [`Self::lower_logical`] and deliberately not the same
    /// test. `||` asks whether the left operand is *truthy*, so `0 || 1` is
    /// `1`; `??` asks whether it is `null` or `undefined`, so `0 ?? 1` is `0`.
    /// Telling those apart is the whole reason the operator exists, which is
    /// why this is its own lowering rather than a desugaring to `||`.
    ///
    /// The left operand is lowered once, before the branch, so it is evaluated
    /// once however the test goes.
    pub(super) fn lower_nullish(
        &mut self,
        id: NodeId,
        left: NodeId,
        right: NodeId,
    ) -> Result<ValueId, Diagnostic> {
        if let Some(read) = self.begin_tested_index(left) {
            return self.indexed_or_else(id, read?, right, true, None);
        }
        if self.has_tested_indexed_chain(left) {
            return self.indexed_chain_or_else(id, left, right);
        }
        let first = self.lower_expression(left)?;
        self.observe_indexed_absence(left, first);
        let Some(absent) = self.absence_of(left, first) else {
            // Nothing to test. A value with no room for an absence is never
            // absent, so the result is the left operand and the right one is
            // never evaluated -- which is what the specification says happens,
            // rather than an optimization of it. TypeScript permits the shape
            // and reports it as unnecessary.
            if self.answered_type(id).is_some() {
                return self.the_only_arm(id, left, first);
            }
            return self.narrowed(id, first);
        };
        // A present value of another kind than its type's goes on as it is.
        let present = if self.answered_type(id) == Some(HirType::Erased) {
            Branch::Kept(left, first)
        } else {
            Branch::Present(first)
        };
        self.lower_branching_value(id, absent, Branch::Expression(right), present)
    }

    /// `a && b` and `a || b`, which do not evaluate `b` unless they have to.
    pub(super) fn lower_logical(
        &mut self,
        id: NodeId,
        and: bool,
        left: NodeId,
        right: NodeId,
    ) -> Result<ValueId, Diagnostic> {
        // A logical value can forward the actual falsy element. Only collapse
        // it to a bool when the enclosing syntax asks for its truthiness.
        if self.tested_index(self.through_parentheses(left)).is_some()
            && let Some(ty) = self.indexed_logical_result(id)
            && let Some(read) = self.begin_tested_index(left)
        {
            let read = read?;
            if and {
                return self.indexed_observation(id, read, IndexUse::And(right, ty));
            }
            return self.indexed_or_else(id, read, right, false, Some(ty));
        }
        let first = self.lower_expression(left)?;
        // **A dead operand is not lowered**, which is [`Self::folded_branch`]'s
        // rule one operator over and for the same reason: a construct the
        // program cannot reach should not decide whether it compiles.
        // `isDevelopment && typeof console.createTask === "function"` with
        // `isDevelopment` a `const` bound to `false` is React's own guard, and
        // the `if` spelling of it has folded since `7c3fc82f9` while this one
        // still refused -- for a `console` member on the side that never runs.
        //
        // It is a **lowering** change and not an analysis one, which is the part
        // that took a wrong turn first: the refusal is raised *while lowering*
        // the dead operand, so `children_that_run` -- which decides what a walk
        // over already-lowered code visits -- never sees it. There is nothing to
        // prune afterwards, because the diagnostic happens on the way in.
        //
        // No `hoists_out_of` guard, and that is a difference in the language
        // rather than an omission: a dead *statement* can declare a `var` or a
        // `function` that outlives it, and an expression has neither form to
        // declare. Skipping the operand is also exactly what JavaScript does --
        // `false && f()` never calls `f` -- so this is short-circuiting rather
        // than an optimisation, and the only thing it changes is what a program
        // has to be able to compile in order to run.
        //
        // `left` is still lowered. `f() && b` where `f` returns `false` decides
        // the operator and still makes the call.
        // An operand that is an object whatever runs decides it too: `obj &&
        // flag` is `flag`, and the other arm would be the object read as the
        // boolean the expression is typed (`blockers/an-object-and-a-boolean-as-a-value`).
        if let Some(known) = self
            .decided_condition_value(left)
            .or_else(|| self.never_falsy(left).then_some(true))
        {
            let short_circuits = if and { !known } else { known };
            // `false && b` is `false` and `true || b` is `true`: the answer is
            // the operand already lowered.
            if short_circuits {
                return self.the_only_arm(id, left, first);
            }
            // `true && b` is `b`, and `false || b` is `b`, whatever `b`'s type.
            let second = self.lower_expression(right)?;
            return self.the_only_arm(id, right, second);
        }
        if and && let Some(answer) = self.after_a_missing_entry(id, (left, first), right)? {
            return Ok(answer);
        }
        let condition = self.truthy(id, first);
        // `a && b` is `b` when `a` is truthy and `a` otherwise; `a || b` is the
        // other way round. Neither yields a bool in general — `0 || 5` is `5`.
        // `&&` keeps its first operand where it is *falsy*, and `undefined` is
        // falsy -- so that arm is `Value` and not `Present`.
        let (then_branch, else_branch) = if and {
            let first = if self.short_circuits_on_an_absence(self.through_parentheses(left))
                && self.type_of(id) == Some(HirType::Erased)
            {
                self.coerce(first, &HirType::Erased, left)?
            } else {
                first
            };
            (Branch::Expression(right), Branch::Kept(left, first))
        } else {
            (Branch::Present(first), Branch::Expression(right))
        };
        self.lower_branching_value(id, condition, then_branch, else_branch)
    }

    /// A value as a condition, by JavaScript's rules.
    /// Whether an expression is an object whatever runs, so never falsy: its
    /// type an object, an array, a tuple, a function or a symbol.
    ///
    /// **Read off the declared type where the expression reads a binding or a
    /// property**, never the narrowed one at the read: a `Foo | null` the checker
    /// narrowed to `Foo` is stale where a closure assigns the binding, which is
    /// the hazard [`checked_boolean`] guards against. Any other
    /// expression -- a call, a `new`, a literal -- is not a narrowing of
    /// anything, and its own type is the answer.
    fn never_falsy(&self, node: NodeId) -> bool {
        if self
            .unassigned_read(self.through_parentheses(node))
            .is_some()
            || self.may_be_a_missing_entry(node)
        {
            return false;
        }
        let declared = match self.kind_of(node) {
            Some(syntax::PARENTHESIZED_EXPRESSION) => {
                return self
                    .children(node)
                    .first()
                    .is_some_and(|inner| self.never_falsy(*inner));
            }
            Some(syntax::IDENTIFIER) => self
                .node(node)
                .symbol
                .and_then(|symbol| self.snapshot.symbols.get(symbol.0 as usize))
                .and_then(|record| record.ty),
            // The property as its object's type declares it.
            Some(syntax::PROPERTY_ACCESS_EXPRESSION) => {
                let parts = self.children(node);
                let (Some(object), Some(member)) = (parts.first(), parts.last()) else {
                    return false;
                };
                let name = self.literal_name(*member);
                self.snapshot
                    .node_types
                    .get(object)
                    .and_then(|ty| self.snapshot.types.get(ty.0 as usize))
                    .and_then(|record| match &record.kind {
                        TypeKind::Object { properties } => properties
                            .iter()
                            .find(|property| property.name.public_name() == name.as_deref())
                            .map(|property| property.ty),
                        #[expect(
                            clippy::match_same_arms,
                            reason = "keep audited semantic type variants explicit"
                        )]
                        TypeKind::NonPrimitive | TypeKind::UniqueSymbol => None,
                        _ => None,
                    })
            }
            _ => self.snapshot.node_types.get(&node).copied(),
        };
        let Some(declared) = declared else {
            return false;
        };
        let always = |ty: TypeId| {
            matches!(
                self.snapshot
                    .types
                    .get(ty.0 as usize)
                    .map(|record| &record.kind),
                Some(
                    TypeKind::Object { .. }
                        | TypeKind::Array(_)
                        | TypeKind::Tuple(_)
                        | TypeKind::Function(_)
                        | TypeKind::Symbol
                        | TypeKind::UniqueSymbol
                        | TypeKind::NonPrimitive
                )
            )
        };
        match self
            .snapshot
            .types
            .get(declared.0 as usize)
            .map(|record| &record.kind)
        {
            Some(TypeKind::Union(members)) => members.iter().all(|member| always(*member)),
            #[expect(
                clippy::match_same_arms,
                reason = "keep audited semantic type variants explicit"
            )]
            Some(TypeKind::NonPrimitive | TypeKind::UniqueSymbol) => always(declared),
            _ => always(declared),
        }
    }

    pub(super) fn truthy(&mut self, id: NodeId, value: ValueId) -> ValueId {
        // A bool is already its own condition; anything else needs the rule.
        if matches!(self.values[value.0 as usize].ty, HirType::Bool) {
            return value;
        }
        let origin = self.origin(id);
        self.push(
            OpKind::Unary {
                op: UnOp::Truthy,
                operand: value,
            },
            HirType::Bool,
            origin,
        )
    }

    /// The arm a conditional the checker has already decided actually reaches.
    ///
    /// Returns its argument when there is nothing to decide, so a caller can ask
    /// without first knowing whether it has a conditional in hand.
    ///
    /// `child_slots` rather than filtering the punctuation out of `children`,
    /// because `lower_conditional` reads the arms that way and a second spelling
    /// of "which child is `whenFalse`" is a second thing to get wrong. Nested
    /// conditionals resolve to the end -- `a ? b : c ? d : e` with both tests
    /// decided is one name -- and the loop is bounded because every step moves
    /// strictly into a child.
    pub(super) fn decided_arm(&self, at: NodeId) -> NodeId {
        let mut at = at;
        while self.kind_of(at) == Some(syntax::CONDITIONAL_EXPRESSION) {
            let Some([Some(condition), _, Some(when_true), _, Some(when_false)]) =
                self.child_slots::<5>(at)
            else {
                break;
            };
            let Some(known) = self.statically_decided(condition) else {
                break;
            };
            at = if known { when_true } else { when_false };
        }
        at
    }

    /// Whether an expression can be skipped when only its effects are wanted.
    ///
    /// Deliberately a short list of forms that *cannot* run anything rather
    /// than an analysis of which ones do: a name, `this`, and the literals. A
    /// form missing from it is lowered, which costs nothing but a value nobody
    /// reads, and a form wrongly added to it would silently drop a call.
    pub(super) fn cannot_have_effects(&self, id: NodeId) -> bool {
        matches!(
            self.kind_of(id),
            Some(
                syntax::IDENTIFIER
                    | syntax::THIS_KEYWORD
                    | syntax::NULL_KEYWORD
                    | syntax::STRING_LITERAL
                    | syntax::NUMERIC_LITERAL
                    | syntax::TRUE_KEYWORD
                    | syntax::FALSE_KEYWORD
            )
        )
    }
}

/// Whether skipping a statement would lose a binding that outlives it.
pub(crate) fn hoists_out_of(snapshot: &SemanticSnapshot, at: NodeId) -> bool {
    let node = &snapshot.nodes[at.0 as usize];
    match walk::kind_of(snapshot, at) {
        Some(syntax::FUNCTION_DECLARATION) => return true,
        Some(syntax::VARIABLE_DECLARATION_LIST)
            if VariableKind::from_flags(node.flags) == VariableKind::Var =>
        {
            return true;
        }
        _ => {}
    }
    node.children
        .iter()
        .any(|&child| hoists_out_of(snapshot, child))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hir::lower::LoweringSnapshot;
    use nts_diagnostics::{Location, SourceId, Span};

    fn with_join_block(test: impl FnOnce(&mut FuncBuilder<'_>, BlockId, &Origin)) {
        let snapshot = SemanticSnapshot::default();
        let lowering = LoweringSnapshot::new(&snapshot);
        let mut builder = FuncBuilder::probe(&lowering);
        let block = builder.new_block();
        let origin = Origin::source(Location {
            file: SourceId(0),
            span: Span::new(0, 1),
        });
        test(&mut builder, block, &origin);
    }

    #[test]
    fn binding_join_installs_an_agreed_rebinding() {
        with_join_block(|builder, block, origin| {
            let entry = builder.push(OpKind::ConstFloat(0.0), HirType::NUMBER, origin.clone());
            let agreed = builder.push(OpKind::ConstFloat(1.0), HirType::NUMBER, origin.clone());
            let arms = [(0, agreed)].into_iter().collect();
            let joined = builder
                .join_bindings(
                    NodeId(0),
                    block,
                    origin,
                    [(0, entry)].into_iter().collect(),
                    &arms,
                    &arms,
                )
                .expect("a join with no disagreements");
            assert_eq!(joined.live[&0], agreed);
            assert_eq!(joined.first_args, Vec::<ValueId>::new());
            assert_eq!(joined.second_args, Vec::<ValueId>::new());
            assert_eq!(
                builder.blocks[block.0 as usize].params,
                Vec::<ValueId>::new()
            );
        });
    }

    #[test]
    fn binding_join_types_parameters_and_orders_arguments_by_symbol() {
        with_join_block(|builder, block, origin| {
            let yes = builder.push(OpKind::ConstBool(true), HirType::Bool, origin.clone());
            let no = builder.push(OpKind::ConstBool(false), HirType::Bool, origin.clone());
            let zero = builder.push(OpKind::ConstFloat(0.0), HirType::NUMBER, origin.clone());
            let one = builder.push(OpKind::ConstFloat(1.0), HirType::NUMBER, origin.clone());
            let joined = builder
                .join_bindings(
                    NodeId(0),
                    block,
                    origin,
                    [(8, yes), (2, zero)].into_iter().collect(),
                    &[(8, no), (2, one)].into_iter().collect(),
                    &[(8, yes), (2, zero)].into_iter().collect(),
                )
                .expect("both sides of each binding have the same type");
            assert_eq!(joined.first_args, [one, no]);
            assert_eq!(joined.second_args, [zero, yes]);
            let params = &builder.blocks[block.0 as usize].params;
            assert_eq!(params.as_slice(), [joined.live[&2], joined.live[&8]]);
            assert_eq!(builder.values[params[0].0 as usize].ty, HirType::NUMBER);
            assert_eq!(builder.values[params[1].0 as usize].ty, HirType::Bool);
        });
    }

    #[test]
    fn binding_join_uses_the_entry_value_when_an_arm_has_no_binding() {
        with_join_block(|builder, block, origin| {
            let entry = builder.push(OpKind::ConstFloat(0.0), HirType::NUMBER, origin.clone());
            let reassigned = builder.push(OpKind::ConstFloat(1.0), HirType::NUMBER, origin.clone());
            let joined = builder
                .join_bindings(
                    NodeId(0),
                    block,
                    origin,
                    [(0, entry)].into_iter().collect(),
                    &FxHashMap::default(),
                    &[(0, reassigned)].into_iter().collect(),
                )
                .expect("the entry and reassigned values have the same type");
            assert_eq!(joined.first_args, [entry]);
            assert_eq!(joined.second_args, [reassigned]);
            assert_eq!(builder.blocks[block.0 as usize].params, [joined.live[&0]]);
        });
    }

    #[test]
    fn binding_join_carries_an_unchanged_binding_without_a_parameter() {
        with_join_block(|builder, block, origin| {
            let entry = builder.push(OpKind::ConstBool(true), HirType::Bool, origin.clone());
            let arms: FxHashMap<_, _> = [(0, entry)].into_iter().collect();
            let joined = builder
                .join_bindings(NodeId(0), block, origin, arms.clone(), &arms, &arms)
                .expect("the arms agree with entry");
            assert_eq!(joined.live[&0], entry);
            assert_eq!(joined.first_args, Vec::<ValueId>::new());
            assert_eq!(joined.second_args, Vec::<ValueId>::new());
            assert_eq!(
                builder.blocks[block.0 as usize].params,
                Vec::<ValueId>::new()
            );
        });
    }
}
