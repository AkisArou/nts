//! What a call of a generic copy hands back.
//!
//! The checker types a call by its own reduction of the callee's result, and
//! that reduction can say less than the copy does. `f<T>(xs: T[]) { return
//! xs[1]!; }` results in `T & {}`, which the copy holds as it holds `T`: a
//! `!` asserts and tests nothing. At a `T` of `number | null` the checker
//! calls the result `number`, so a call typed by the checker read the tagged
//! `null` the copy returned as a double.
//!
//! The call is typed by the copy instead: its declared result, represented by
//! what the copy binds ([`FuncBuilder::copy_answer`]). Where the copy may
//! answer an absence the checker left out, the call is one more read the
//! checker claims too much of, and each consumer takes it as it takes those
//! ([`claimed_reads`](super::claimed_reads)): one with room for the absence
//! has it, arithmetic converts it, and any other stops by name.
//!
//! What `x && y` keeps of a falsy `x: T` is the other thing the checker leaves
//! out. [`kept_falsy`](super::kept_falsy) finds it and follows it; it is
//! answered here, so that no consumer asks which of the two it reads.

use super::representations::{Representation, representation_within};
use super::{
    Diagnostic, FuncBuilder, HirType, NodeId, TypeId, TypeKind, ValueId, absence, assertions,
    claimed_reads, kept_falsy::Flow, names_a_body, provided, syntax,
};
use crate::hir::generics::{Sources, Substitution};

/// The result of one copy, where the checker's type for the call leaves out an
/// absence it may be.
#[derive(Debug, Clone)]
pub(super) struct Answer {
    /// The copy's result representation, which the call has.
    pub(super) stored: HirType,
    pub(super) null: bool,
    pub(super) undefined: bool,
    /// What of it an `x && y` kept of a falsy `x` ([`kept_falsy`]).
    pub(super) kept: Option<Flow>,
}

/// The types a body's `return`s give, and whether it can end without one.
pub(super) type Returned = (Vec<TypeId>, bool);

/// The types each `return` of `declaration` gives, once each, and whether the
/// body can also end without one of them.
///
/// The frontend leaves a generic signature's inferred result shallow, because
/// expanding it can instantiate without end. The returned expressions have
/// types of their own.
fn returned_types(probe: &FuncBuilder<'_>, declaration: NodeId) -> Returned {
    probe
        .snapshot
        .returned
        .borrow_mut()
        .entry(declaration)
        .or_insert_with(|| read_returned_types(probe, declaration))
        .clone()
}

fn read_returned_types(probe: &FuncBuilder<'_>, declaration: NodeId) -> Returned {
    let Some(&body) = probe.children(declaration).last() else {
        return (Vec::new(), true);
    };
    let mut types = Vec::new();
    if probe.kind_of(body) != Some(syntax::BLOCK) {
        types.extend(probe.snapshot.node_types.get(&body).copied());
        return (types, false);
    }
    let ends = probe
        .children(body)
        .last()
        .and_then(|&last| probe.kind_of(last));
    let mut bare = !matches!(
        ends,
        Some(syntax::RETURN_STATEMENT | syntax::THROW_STATEMENT)
    );
    let mut pending = vec![body];
    while let Some(node) = pending.pop() {
        let kind = probe.kind_of(node);
        if kind == Some(syntax::RETURN_STATEMENT) {
            match probe.children(node).first() {
                Some(value) => {
                    if let Some(&ty) = probe.snapshot.node_types.get(value)
                        && !types.contains(&ty)
                    {
                        types.push(ty);
                    }
                }
                None => bare = true,
            }
        } else if !names_a_body(kind) && kind != Some(syntax::CONSTRUCTOR) {
            pending.extend(probe.children(node));
        }
    }
    (types, bare)
}

impl FuncBuilder<'_> {
    /// Whether `result` is a result the frontend left shallow: nobody wrote
    /// it, and its record names no member and no argument (`Array` rather than
    /// the array it is).
    fn is_a_shallow_result(&self, declaration: NodeId, result: TypeId) -> bool {
        matches!(
            self.snapshot
                .types
                .get(result.0 as usize)
                .map(|record| &record.kind),
            Some(TypeKind::Structured)
        ) && self
            .snapshot
            .type_arguments
            .get(&result)
            .is_none_or(Vec::is_empty)
            && !self.annotated(declaration)
    }

    /// `result`, or the type its one returned expression has where the
    /// frontend left `result` shallow.
    pub(super) fn inferred_result(&self, declaration: NodeId, result: TypeId) -> TypeId {
        if !self.is_a_shallow_result(declaration, result) {
            return result;
        }
        match returned_types(self, declaration) {
            (types, false) if types.len() == 1 => types[0],
            _ => result,
        }
    }

    /// A shallow result several `return`s give, which nothing names one layout
    /// for: tagged, so that each value says what it is.
    pub(super) fn shallow_result(&self, declaration: NodeId, result: TypeId) -> Option<HirType> {
        (self.is_a_shallow_result(declaration, result) && provided(self.snapshot, result).is_none())
            .then_some(HirType::Erased)
    }

    /// What the expression at `node` answers where this copy, or the copy a
    /// call reaches, may give a value the checker's type leaves out: a call, a
    /// name that holds one, and an operator that passes a falsy operand on.
    pub(super) fn copy_answer(&self, node: NodeId) -> Option<Answer> {
        let node = self.through_parentheses(node);
        match self.kind_of(node)? {
            syntax::CALL_EXPRESSION => match (self.call_answer(node), self.kept_result(node)) {
                (Some(called), Some(kept)) => Some(Answer {
                    stored: if called.stored == HirType::Erased {
                        HirType::Erased
                    } else {
                        kept.stored
                    },
                    null: called.null || kept.null,
                    undefined: called.undefined || kept.undefined,
                    kept: kept.kept,
                }),
                (called, kept) => called.or(kept),
            },
            syntax::BINARY_EXPRESSION | syntax::CONDITIONAL_EXPRESSION => self.kept_operator(node),
            syntax::PROPERTY_ACCESS_EXPRESSION | syntax::ELEMENT_ACCESS_EXPRESSION => {
                self.kept_member(node).or_else(|| self.getter_answer(node))
            }
            syntax::IDENTIFIER => {
                if let Some(kept) = self.kept_name(node) {
                    return Some(kept);
                }
                let symbol = self.node(node).symbol?;
                let [declaration] = self.snapshot.symbols.get(symbol.0 as usize)?.declarations[..]
                else {
                    return None;
                };
                let answer = self.copy_answer(self.called_initializer(declaration)?)?;
                self.has_its_own_storage(declaration).then_some(answer)
            }
            _ => None,
        }
    }

    /// What the call at `node` hands back where its copy's declared result has
    /// an absence the checker's type for the call leaves out.
    fn call_answer(&self, node: NodeId) -> Option<Answer> {
        let (declaration, substitution, sources) = self.copy_called_at(node)?;
        let result = self.declared_result_type(declaration)?;
        let copy = Representation {
            substitution: &substitution,
            sources: &sources,
            cast_faces: &self.hierarchy.cast_faces,
            kept: Some(&self.kept),
        };
        self.answer_from_copy(node, declaration, result, &copy)
    }

    pub(super) fn answer_from_copy(
        &self,
        node: NodeId,
        declaration: NodeId,
        result: TypeId,
        copy: &Representation<'_>,
    ) -> Option<Answer> {
        let checked = *self.snapshot.node_types.get(&node)?;
        let claimed = self.parts_of(checked);
        // Several `return`s of a shallow result leave a value that says for
        // itself what it is.
        let tagged = self.shallow_result(declaration, result);
        let given = if tagged.is_some() {
            let mut given = absence::Parts::default();
            let (types, ends_without) = returned_types(self, declaration);
            given.undefined = ends_without;
            for ty in types {
                let part = absence::parts_within(self.snapshot, ty, Some(copy));
                given.present.extend(part.present);
                given.null |= part.null;
                given.undefined |= part.undefined;
            }
            given
        } else {
            absence::parts_within(self.snapshot, result, Some(copy))
        };
        let leaves_out = given.null && !claimed.null || given.undefined && !claimed.undefined;
        let untagged = tagged.is_some() && self.represent(checked) != tagged;
        if !(leaves_out || untagged) || given.present.is_empty() {
            return None;
        }
        let stored = match tagged {
            Some(tagged) => tagged,
            None => representation_within(self.snapshot, result, &mut Vec::new(), copy)?,
        };
        // A native handle's null is its library's to describe.
        matches!(stored, HirType::Erased | HirType::Managed(_)).then_some(Answer {
            stored,
            null: given.null,
            undefined: given.undefined,
            kept: None,
        })
    }

    /// The call `declaration` is initialized with, where no annotation gives
    /// the name another type and its storage is this rule's to choose
    /// ([`Self::has_its_own_storage`]).
    pub(super) fn answer_initializer(&self, declaration: NodeId) -> Option<NodeId> {
        self.called_initializer(declaration)
            .filter(|_| self.has_its_own_storage(declaration))
    }

    /// What a function's own name holds what a copy answered as, which every
    /// later write of it takes too: a join of the two has one representation.
    pub(super) fn answer_storage(&self, symbol: u32) -> Option<HirType> {
        if self.holds_a_kept_tag(symbol) {
            return Some(HirType::Erased);
        }
        let record = self.snapshot.symbols.get(symbol as usize)?;
        let [declaration] = record.declarations[..] else {
            return None;
        };
        self.answered_type(self.answer_initializer(declaration)?)
    }

    /// The call an unannotated `declaration` of a name is initialized with.
    fn called_initializer(&self, declaration: NodeId) -> Option<NodeId> {
        if self.kind_of(declaration) != Some(syntax::VARIABLE_DECLARATION) {
            return None;
        }
        let [Some(name), _, None, Some(initializer)] = self.child_slots::<4>(declaration)? else {
            return None;
        };
        let initializer = self.through_parentheses(initializer);
        (self.kind_of(name) == Some(syntax::IDENTIFIER)
            && self.kind_of(initializer) == Some(syntax::CALL_EXPRESSION))
        .then_some(initializer)
    }

    /// Whether every mention of the name `declaration` declares reads the one
    /// slot this rule types: each is in the function that declares it, or it
    /// is a global [`settle_globals`] typed.
    fn has_its_own_storage(&self, declaration: NodeId) -> bool {
        let Some(symbol) = self
            .children(declaration)
            .first()
            .and_then(|&name| self.node(name).symbol)
        else {
            return false;
        };
        match super::closed_calls::enclosing_function(self, declaration) {
            None => self.module.answers.contains(&symbol.0),
            owner => self
                .snapshot
                .mentions_of(symbol)
                .iter()
                .all(|&at| super::closed_calls::enclosing_function(self, at) == owner),
        }
    }

    /// Whether the value at `id` fills a binding [`Self::answer_initializer`]
    /// types by it, or goes on to one that holds its tag: the readers of either
    /// take the absence.
    pub(super) fn fills_an_answer(&self, id: NodeId) -> bool {
        if self.passes_its_tag_on(id) {
            return true;
        }
        let mut at = id;
        while let Some(parent) = self.syntactic_parent(at) {
            if self.kind_of(parent) != Some(syntax::PARENTHESIZED_EXPRESSION) {
                return self.answer_initializer(parent).is_some()
                    && self.children(parent).last() == Some(&at);
            }
            at = parent;
        }
        false
    }

    /// The declaration the call at `call` runs, and what the copy it names
    /// binds: a generic function's own parameters, and those of the class
    /// instance a method is called on.
    fn copy_called_at(&self, call: NodeId) -> Option<(NodeId, Substitution, Sources)> {
        let callee = self.snapshot.call_targets.get(&call)?.callee?;
        let declaration = self.implementation_of(callee);
        let mut bound: Option<(Substitution, Sources)> = self
            .calls
            .generic
            .and_then(|generic| generic.copies.get(&declaration))
            .and_then(|copies| {
                let suffix = self.calls.suffix(call)?;
                copies.iter().find(|copy| &copy.suffix == suffix)
            })
            .map(|copy| (copy.substitution.clone(), copy.sources.clone()));
        if self.kind_of(declaration) == Some(syntax::METHOD_DECLARATION)
            && let Some(instance) = self.class_instance_called_on(call, declaration)
        {
            let (substitution, sources) = bound.get_or_insert_with(Default::default);
            substitution.absorb(instance.substitution.clone());
            sources.absorb_concrete(instance.sources.clone());
        }
        let (substitution, sources) = bound?;
        Some((declaration, substitution, sources))
    }

    /// The instance of the generic class declaring `method` that the call's
    /// receiver is, itself or through its bases.
    pub(super) fn class_instance_called_on(
        &self,
        call: NodeId,
        method: NodeId,
    ) -> Option<&crate::hir::generics::Instantiation> {
        let access = self.through_parentheses(*self.children(call).first()?);
        let (receiver, _) = self.member_access_key(access)?;
        self.class_instance_of_member(receiver, method)
    }

    pub(super) fn class_instance_of_member(
        &self,
        receiver: NodeId,
        member: NodeId,
    ) -> Option<&crate::hir::generics::Instantiation> {
        let class = self.syntactic_parent(member)?;
        let receiver = *self.snapshot.node_types.get(&receiver)?;
        let receiver = self.class_behind(self.present_part(receiver).unwrap_or(receiver));
        let mut at = self.substitution.instance_of(receiver).unwrap_or(receiver);
        for _ in 0..16 {
            let declared_here = self
                .snapshot
                .types
                .get(at.0 as usize)?
                .symbol
                .and_then(|symbol| self.snapshot.symbols.get(symbol.0 as usize))
                .is_some_and(|symbol| symbol.declarations.contains(&class));
            if declared_here {
                return self.class_instances.get(&at);
            }
            at = *self.snapshot.base_types.get(&at)?.first()?;
        }
        None
    }

    /// The representation the expression at `id` has: the copy's own, where the
    /// checker's leaves out a value it may be.
    pub(super) fn answered_type(&self, id: NodeId) -> Option<HirType> {
        self.copy_answer(id).map(|answer| answer.stored)
    }

    /// The value the expression at `id` answered, as its consumer takes it.
    pub(super) fn take_answer(
        &mut self,
        id: NodeId,
        value: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        if self.copy_answer(id).is_none() {
            return Ok(value);
        }
        if self.values[value.0 as usize].ty == HirType::Erased {
            return claimed_reads::narrowed(self, id, value);
        }
        // A pointer has room for the absence and its type does not say so. A
        // consumer that passes it on or asks takes it as it is; one that reads
        // through it would follow a null pointer.
        if self.reads_through(id)
            && let Some(absent) = self.absence_of(id, value)
        {
            assertions::decline_when(
                self,
                id,
                absent,
                "a generic function's result read as present, which it is not",
            );
        }
        Ok(value)
    }

    /// Whether the consumer of `id` reads a member or an element of it, or
    /// walks it, with no `?.` to ask first.
    pub(super) fn reads_through(&self, id: NodeId) -> bool {
        let mut at = id;
        while let Some(parent) = self.syntactic_parent(at) {
            match self.kind_of(parent) {
                Some(syntax::PARENTHESIZED_EXPRESSION) => at = parent,
                Some(syntax::PROPERTY_ACCESS_EXPRESSION | syntax::ELEMENT_ACCESS_EXPRESSION) => {
                    return self.children(parent).first() == Some(&at)
                        && self.optional_chain_link(parent) != (Some(at), true);
                }
                Some(syntax::SPREAD_ELEMENT) => return true,
                Some(syntax::FOR_OF_STATEMENT) => {
                    return self.children(parent).last() != Some(&at);
                }
                _ => return false,
            }
        }
        false
    }
}

/// Type each unannotated module binding by the copy its initializer calls,
/// where that copy may answer an absence the checker's type leaves out.
///
/// The module scope is collected before the program's copies are, so its slots
/// have the checker's types until here. A published binding keeps its own: its
/// readers outside have that type and no tag to test.
pub(super) fn settle_globals(
    snapshot: &super::LoweringSnapshot<'_>,
    module: &mut super::ModuleScope,
    generics: &crate::hir::generics::GenericFunctions,
    class_instances: &std::rc::Rc<
        rustc_hash::FxHashMap<TypeId, crate::hir::generics::Instantiation>,
    >,
) {
    let mut probe = FuncBuilder::probe(snapshot);
    probe.calls.generic = Some(generics);
    probe.class_instances = std::rc::Rc::clone(class_instances);
    let mut published = None;
    let answers: Vec<(u32, HirType)> = module
        .deferred
        .iter()
        .filter(|&(symbol, &initializer)| {
            module.variables.contains_key(symbol)
                && probe.syntactic_parent(initializer).is_some_and(|at| {
                    probe.kind_of(at) == Some(syntax::VARIABLE_DECLARATION)
                        && matches!(probe.child_slots::<4>(at), Some([_, _, None, Some(_)]))
                        && !super::module_bindings::published_binding(
                            &probe,
                            &mut published,
                            at,
                            nts_semantic_schema::SymbolId(*symbol),
                        )
                })
        })
        .filter_map(|(symbol, initializer)| Some((*symbol, probe.answered_type(*initializer)?)))
        .collect();
    for (symbol, stored) in answers {
        let global = module.variables[&symbol] as usize;
        module.types[global] = stored.clone();
        module.globals[global].ty = stored;
        module.answers.insert(symbol);
    }
}
