//! What `x && y` keeps of an `x` that is falsy, wherever that value goes.
//!
//! The checker knows no falsy part of a type parameter: for an `x: T`, `x && y`
//! has the type of `y` alone. In the copy where `T` is `string | null` the
//! value can still be that null, and in one where `T` is `number` it can be 0.
//!
//! So the type of the operator says what the checker says plus what this copy's
//! `x` adds ([`Flow`]), and it is decided once, by the operator's own operands
//! ([`FuncBuilder::kept_operator`]). An absence one null pointer can say costs
//! nothing: the value is held as `y` is. Two absences, or a falsy `x` of
//! another kind than `y`, need the tagged value.
//!
//! A name, a parameter and a function's result hold what is put in them, so
//! each has an answer of its own per copy ([`Kept`]), settled over the whole
//! program before any body is lowered ([`settle`]). A consumer asks what it
//! reads ([`FuncBuilder::copy_answer`]) and never where the value came from.

use super::closed_calls::Functions;
use super::generic_results::Answer;
use super::{
    Copy, FuncBuilder, HirType, LoweringSnapshot, ManagedType, NodeId, Shared, SymbolId, TypeId,
    TypeKind, instantiation_suffix, parameters_of, syntax,
};
use nts_semantic_schema::{DeclarationModifiers, LiteralValue, walk};
use rustc_hash::{FxHashMap, FxHashSet};
use std::rc::Rc;

/// The kinds a falsy value that is not an absence can have, as a set.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Falsy(u8);

impl Falsy {
    const STRING: Self = Self(1);
    const NUMBER: Self = Self(1 << 1);
    const BOOLEAN: Self = Self(1 << 2);
    const BIGINT: Self = Self(1 << 3);
    const ANY: Self = Self(0b1111);

    const fn and(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    const fn is_none(self) -> bool {
        self.0 == 0
    }

    /// The kind a representation holds, where it holds one that can be falsy.
    const fn held_by(ty: &HirType) -> Self {
        match ty {
            HirType::Float { .. } | HirType::Int { .. } => Self::NUMBER,
            HirType::Bool => Self::BOOLEAN,
            HirType::BigInt | HirType::Managed(ManagedType::BoxedBigInt) => Self::BIGINT,
            HirType::Managed(ManagedType::String) => Self::STRING,
            HirType::Erased => Self::ANY,
            _ => Self(0),
        }
    }

    /// The kinds of `self` that `ty` has no room for.
    const fn outside(self, ty: &HirType) -> Self {
        Self(self.0 & !Self::held_by(ty).0)
    }
}

/// The falsy values an expression passes on past its checker type.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Flow {
    null: bool,
    undefined: bool,
    falsy: Falsy,
}

impl Flow {
    const fn and(self, other: Self) -> Self {
        Self {
            null: self.null || other.null,
            undefined: self.undefined || other.undefined,
            falsy: self.falsy.and(other.falsy),
        }
    }

    const fn is_none(self) -> bool {
        !self.null && !self.undefined && self.falsy.is_none()
    }
}

/// A place that holds what is put in it: a binding or a parameter by its
/// symbol, or what a function's `return`s give.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Slot {
    Name(SymbolId),
    Result(NodeId),
}

/// What each slot holds past its checker type, by the copy it is a slot of.
#[derive(Clone, Debug, Default)]
pub(super) struct Kept {
    slots: FxHashMap<Slot, Vec<(String, Held)>>,
    /// Asked before any copy is known: a type parameter may be any falsy
    /// value.
    unresolved: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct Held {
    stored: HirType,
    flow: Flow,
}

impl Kept {
    fn at(&self, slot: Slot, suffix: &str) -> Option<&Held> {
        self.slots
            .get(&slot)?
            .iter()
            .find_map(|(copy, held)| (copy == suffix).then_some(held))
    }

    /// Whether `held` is new for the slot.
    fn put(&mut self, slot: Slot, suffix: String, held: Held) -> bool {
        let copies = self.slots.entry(slot).or_default();
        match copies.iter_mut().find(|(copy, _)| *copy == suffix) {
            Some((_, had)) if *had == held => false,
            Some((_, had)) => {
                *had = held;
                true
            }
            None => {
                copies.push((suffix, held));
                true
            }
        }
    }
}

/// Whether `ty` mentions a type parameter where its value would be one.
fn names_a_parameter(snapshot: &LoweringSnapshot<'_>, ty: TypeId, depth: u32) -> bool {
    if depth > 8 {
        return true;
    }
    match snapshot.types.get(ty.0 as usize).map(|record| &record.kind) {
        Some(TypeKind::TypeParameter { is_this, .. }) => !is_this,
        Some(TypeKind::Conditional { .. } | TypeKind::IndexedAccess { .. }) => true,
        Some(TypeKind::Union(members) | TypeKind::Intersection(members)) => members
            .iter()
            .any(|member| names_a_parameter(snapshot, *member, depth + 1)),
        _ => false,
    }
}

/// Every `x && y` whose `x` is typed by a type parameter: where the checker's
/// type can leave a falsy value out.
fn generic_ands(snapshot: &LoweringSnapshot<'_>) -> FxHashSet<NodeId> {
    let probe = FuncBuilder::probe(snapshot);
    (0..snapshot.nodes.len())
        .filter_map(|at| u32::try_from(at).ok().map(NodeId))
        .filter(|&at| {
            probe.kind_of(at) == Some(syntax::BINARY_EXPRESSION)
                && matches!(probe.children(at)[..], [left, operator, _]
                    if probe.kind_of(operator) == Some(syntax::AMPERSAND_AMPERSAND_TOKEN)
                        && snapshot
                            .node_types
                            .get(&probe.through_parentheses(left))
                            .is_some_and(|&ty| names_a_parameter(snapshot, ty, 0)))
        })
        .collect()
}

impl LoweringSnapshot<'_> {
    fn ands_of_a_parameter(&self) -> &FxHashSet<NodeId> {
        self.generic_ands.get_or_init(|| generic_ands(self))
    }

    /// Whether `node` may be a falsy value of a type parameter that its
    /// checker type leaves out, in some copy. Asked before the copies are
    /// made, of a value whose representation would be taken from its type.
    pub(super) fn may_keep_a_parameter(&self, node: NodeId) -> bool {
        !self.ands_of_a_parameter().is_empty()
            && self
                .unresolved_falsy
                .get_or_init(|| {
                    let contexts = Contexts::written();
                    let kept = Kept {
                        unresolved: true,
                        ..Kept::default()
                    };
                    let build = |_: &Copy| FuncBuilder::probe(self);
                    Settling::new(self, &contexts, kept, &build).run().1
                })
                .contains(&node)
    }
}

impl FuncBuilder<'_> {
    /// What the operator at `node` answers past its checker type: `None` where
    /// it answers nothing else, or its value is not one anybody reads.
    pub(super) fn kept_operator(&self, node: NodeId) -> Option<Answer> {
        let flow = self.kept_flow(node)?;
        if flow.is_none() || self.discards_result(node) {
            return None;
        }
        let checked = *self.snapshot.node_types.get(&node)?;
        let held = self.held(self.checked_type_of(node), Some(checked), flow)?;
        Some(self.answer_of(&held, Some(checked)))
    }

    fn kept_flow(&self, node: NodeId) -> Option<Flow> {
        let kept = |at: NodeId| {
            self.copy_answer(at)
                .and_then(|answer| answer.kept)
                .unwrap_or_default()
        };
        if self.kind_of(node) == Some(syntax::CONDITIONAL_EXPRESSION) {
            let [_, _, Some(yes), _, Some(no)] = self.child_slots::<5>(node)? else {
                return None;
            };
            return Some(kept(yes).and(kept(no)));
        }
        let [left, operator, right] = self.children(node)[..] else {
            return None;
        };
        Some(match self.kind_of(operator)? {
            syntax::AMPERSAND_AMPERSAND_TOKEN => {
                let left = self.through_parentheses(left);
                if self.unassigned_read(left).is_some() {
                    return None;
                }
                self.falsy_part(node, left).and(kept(right))
            }
            syntax::BAR_BAR_TOKEN | syntax::COMMA_TOKEN => kept(right),
            syntax::QUESTION_QUESTION_TOKEN => Flow {
                null: false,
                undefined: false,
                ..kept(left)
            }
            .and(kept(right)),
            _ => return None,
        })
    }

    /// What the left operand of the `&&` at `node` is where it is falsy.
    fn falsy_part(&self, node: NodeId, left: NodeId) -> Flow {
        let answered = self.copy_answer(left);
        if answered.is_none() && !self.snapshot.ands_of_a_parameter().contains(&node) {
            return Flow::default();
        }
        let mut flow = answered.map_or_else(Flow::default, |answer| Flow {
            null: answer.null,
            undefined: answer.undefined,
            falsy: answer.kept.unwrap_or_default().falsy,
        });
        let Some(&ty) = self.snapshot.node_types.get(&left) else {
            return flow;
        };
        let parts = self.parts_of(ty);
        flow.null |= parts.null;
        flow.undefined |= parts.undefined;
        for member in parts.present {
            flow = flow.and(self.falsy_member(member, 0));
        }
        flow
    }

    /// The falsy values of one member of a type.
    fn falsy_member(&self, ty: TypeId, depth: u32) -> Flow {
        let of = |falsy| Flow {
            falsy,
            ..Flow::default()
        };
        let any = Flow {
            null: true,
            undefined: true,
            falsy: Falsy::ANY,
        };
        let Some(record) = self.snapshot.types.get(ty.0 as usize) else {
            return of(Falsy::default());
        };
        match &record.kind {
            TypeKind::Any | TypeKind::Unknown => any,
            TypeKind::TypeParameter { is_this: false, .. }
            | TypeKind::Conditional { .. }
            | TypeKind::IndexedAccess { .. }
                if self.kept.unresolved =>
            {
                any
            }
            TypeKind::Literal(literal) => of(match literal {
                LiteralValue::Boolean(false) => Falsy::BOOLEAN,
                LiteralValue::Number(number) if *number == 0.0 => Falsy::NUMBER,
                LiteralValue::String(text) if text.is_empty() => Falsy::STRING,
                LiteralValue::BigInt(digits) if digits == "0" => Falsy::BIGINT,
                _ => Falsy::default(),
            }),
            TypeKind::Union(members) if depth < 8 => {
                members.iter().fold(Flow::default(), |flow, member| {
                    flow.and(self.falsy_member(*member, depth + 1))
                })
            }
            _ => of(self
                .represent(ty)
                .as_ref()
                .map_or(Falsy::default(), Falsy::held_by)),
        }
    }

    /// How a place typed `claimed`, which its checker type represents as
    /// `typed`, holds a value that may be `flow` too. `None` where the type has
    /// room for all of it, or where the place holds no value of the program's.
    fn held(&self, typed: Option<HirType>, claimed: Option<TypeId>, flow: Flow) -> Option<Held> {
        let parts = claimed.map(|ty| self.parts_of(ty)).unwrap_or_default();
        let typed = match typed {
            Some(typed) => typed,
            None if parts.are_only_absences() => HirType::Erased,
            None => return None,
        };
        let another_kind = !flow.falsy.outside(&typed).is_none();
        if !(flow.null && !parts.null || flow.undefined && !parts.undefined || another_kind) {
            return None;
        }
        let both = (flow.null || parts.null) && (flow.undefined || parts.undefined);
        let stored = match typed {
            HirType::Managed(_) if !both && !another_kind => typed,
            HirType::Managed(_)
            | HirType::Erased
            | HirType::Float { .. }
            | HirType::Int { .. }
            | HirType::Bool
            | HirType::BigInt => HirType::Erased,
            _ => return None,
        };
        Some(Held { stored, flow })
    }

    /// `held` as a read the checker types `checked` answers it.
    fn answer_of(&self, held: &Held, checked: Option<TypeId>) -> Answer {
        let parts = checked.map(|ty| self.parts_of(ty)).unwrap_or_default();
        Answer {
            stored: held.stored.clone(),
            null: held.flow.null || parts.null,
            undefined: held.flow.undefined || parts.undefined,
            kept: Some(held.flow),
        }
    }

    /// The copy a mention of `symbol` in this body reads.
    fn copy_of_a_name(&self, symbol: SymbolId) -> &str {
        let module = matches!(
            self.snapshot.symbols.get(symbol.0 as usize).map(|record| &record.declarations[..]),
            Some([declaration, ..]) if self.is_module_scope(*declaration)
        );
        if module { "" } else { &self.suffix }
    }

    fn held_by_a_name(&self, symbol: SymbolId) -> Option<&Held> {
        if self.kept.slots.is_empty() {
            return None;
        }
        let symbol = walk::denoted(self.snapshot, symbol);
        self.kept
            .at(Slot::Name(symbol), self.copy_of_a_name(symbol))
    }

    /// What the name read at `node` holds past its checker type.
    pub(super) fn kept_name(&self, node: NodeId) -> Option<Answer> {
        let held = self.held_by_a_name(self.node(node).symbol?)?;
        Some(self.answer_of(held, self.snapshot.node_types.get(&node).copied()))
    }

    /// What the call at `node` hands back past its checker type.
    pub(super) fn kept_result(&self, node: NodeId) -> Option<Answer> {
        if self.kept.slots.is_empty() {
            return None;
        }
        let (declaration, suffix) = self.copy_run_by(node)?;
        let held = self.kept.at(Slot::Result(declaration), &suffix)?;
        Some(self.answer_of(held, self.snapshot.node_types.get(&node).copied()))
    }

    /// Whether the value of `node` may be a falsy operand its checker type
    /// leaves out.
    pub(super) fn keeps_a_falsy_operand(&self, node: NodeId) -> bool {
        self.copy_answer(node)
            .is_some_and(|answer| answer.kept.is_some())
    }

    /// Whether the name `symbol` holds the tagged value, which every write and
    /// read of it then does.
    pub(super) fn holds_a_kept_tag(&self, symbol: u32) -> bool {
        self.held_by_a_name(SymbolId(symbol))
            .is_some_and(|held| held.stored == HirType::Erased)
    }

    /// Whether this copy of `declaration` returns the tagged value.
    pub(super) fn returns_a_kept_tag(&self, declaration: NodeId) -> bool {
        self.kept
            .at(Slot::Result(declaration), &self.suffix)
            .is_some_and(|held| held.stored == HirType::Erased)
    }

    /// Whether the call at `call` passes its argument `at` to a parameter that
    /// takes the tagged value.
    pub(super) fn passes_a_kept_tag(&self, call: NodeId, at: usize) -> bool {
        !self.kept.slots.is_empty()
            && self.parameter_slot(call, at).is_some_and(|(slot, suffix)| {
                self.kept
                    .at(slot, &suffix)
                    .is_some_and(|held| held.stored == HirType::Erased)
            })
    }

    fn parameter_slot(&self, call: NodeId, at: usize) -> Option<(Slot, String)> {
        let (declaration, suffix) = self.copy_run_by(call)?;
        let parameter = *parameters_of(self, declaration).get(at)?;
        let rest = self
            .children(parameter)
            .into_iter()
            .any(|child| self.kind_of(child) == Some(syntax::DOT_DOT_DOT_TOKEN));
        let name = self.name_node(parameter)?;
        if rest || self.kind_of(name) != Some(syntax::IDENTIFIER) {
            return None;
        }
        let symbol = walk::denoted(self.snapshot, self.node(name).symbol?);
        Some((Slot::Name(symbol), suffix))
    }

    /// The function with a body that `call` runs, and the copy of it.
    fn copy_run_by(&self, call: NodeId) -> Option<(NodeId, String)> {
        let callee = self
            .snapshot
            .call_targets
            .get(&call)
            .and_then(|target| target.callee)
            .filter(|callee| self.defines(*callee))
            .or_else(|| self.function_held_by_a_const(call))?;
        let declaration = self.implementation_of(callee);
        if let Some(suffix) = self.calls.suffix(call) {
            return Some((declaration, suffix.clone()));
        }
        let suffix = if self.kind_of(declaration) == Some(syntax::METHOD_DECLARATION) {
            self.class_instance_called_on(call, declaration)
                .map(|instance| instantiation_suffix(self.snapshot, instance.ty))
                .unwrap_or_default()
        } else if super::closed_calls::enclosing_function(self, declaration).is_some() {
            // A function written in this body is lowered in this body's copy.
            self.suffix.clone()
        } else {
            String::new()
        };
        Some((declaration, suffix))
    }

    /// The function expression a call's callee names through a `const`.
    fn function_held_by_a_const(&self, call: NodeId) -> Option<NodeId> {
        let callee = self.through_parentheses(self.call_site(call)?.callee);
        if self.kind_of(callee) != Some(syntax::IDENTIFIER) {
            return None;
        }
        let held = self.through_parentheses(self.const_initializer_of(self.node(callee).symbol?)?);
        matches!(
            self.kind_of(held),
            Some(syntax::ARROW_FUNCTION | syntax::FUNCTION_EXPRESSION)
        )
        .then_some(held)
    }

    /// Where the value of `node` goes: the operator that passes it on, or the
    /// slots that hold it.
    fn taken_by(&self, node: NodeId) -> Taken {
        let Some(parent) = self.syntactic_parent(node) else {
            return Taken::Read;
        };
        if let Some(site) = self.invocation(parent) {
            let arguments = site.arguments(self);
            let spread = arguments
                .iter()
                .any(|at| self.kind_of(*at) == Some(syntax::SPREAD_ELEMENT));
            return arguments
                .iter()
                .position(|at| *at == node)
                .filter(|_| !spread)
                .and_then(|at| self.parameter_slot(parent, at))
                .map_or(Taken::Read, |(slot, suffix)| Taken::Held(slot, suffix));
        }
        let name = |at: NodeId| {
            (self.kind_of(at) == Some(syntax::IDENTIFIER))
                .then(|| self.node(at).symbol)
                .flatten()
                .map_or(Taken::Read, |symbol| {
                    let symbol = walk::denoted(self.snapshot, symbol);
                    let copy = self.copy_of_a_name(symbol).to_owned();
                    Taken::Held(Slot::Name(symbol), copy)
                })
        };
        let result = |function: NodeId| {
            let modifiers = self.node(function).modifiers;
            // Either hands its caller an object that settles or yields later.
            if modifiers.contains(DeclarationModifiers::ASYNC)
                || modifiers.contains(DeclarationModifiers::GENERATOR)
            {
                return Taken::Read;
            }
            Taken::Held(Slot::Result(function), self.suffix.clone())
        };
        match self.kind_of(parent) {
            Some(syntax::PARENTHESIZED_EXPRESSION) => Taken::Passed(parent),
            Some(syntax::CONDITIONAL_EXPRESSION)
                if self.children(parent).first() != Some(&node) =>
            {
                Taken::Passed(parent)
            }
            Some(syntax::BINARY_EXPRESSION) => {
                let [left, operator, right] = self.children(parent)[..] else {
                    return Taken::Read;
                };
                match self.kind_of(operator) {
                    Some(
                        syntax::AMPERSAND_AMPERSAND_TOKEN
                        | syntax::BAR_BAR_TOKEN
                        | syntax::QUESTION_QUESTION_TOKEN,
                    ) => Taken::Passed(parent),
                    Some(syntax::COMMA_TOKEN) if right == node => Taken::Passed(parent),
                    Some(
                        syntax::EQUALS_TOKEN
                        | syntax::AMPERSAND_AMPERSAND_EQUALS_TOKEN
                        | syntax::BAR_BAR_EQUALS_TOKEN
                        | syntax::QUESTION_QUESTION_EQUALS_TOKEN,
                    ) if right == node => name(self.through_parentheses(left)),
                    _ => Taken::Read,
                }
            }
            Some(syntax::VARIABLE_DECLARATION) => match self.child_slots::<4>(parent) {
                Some([Some(declared), _, _, Some(initializer)]) if initializer == node => {
                    name(declared)
                }
                _ => Taken::Read,
            },
            Some(syntax::RETURN_STATEMENT) => {
                self.enclosing_callable(parent).map_or(Taken::Read, result)
            }
            Some(syntax::ARROW_FUNCTION) if self.children(parent).last() == Some(&node) => {
                result(parent)
            }
            _ => Taken::Read,
        }
    }

    /// Whether the value of `node` goes on with its tag: to an operator that
    /// answers a tagged value, or to a slot that holds one.
    pub(super) fn passes_its_tag_on(&self, node: NodeId) -> bool {
        match self.taken_by(node) {
            Taken::Passed(parent)
                if self.kind_of(parent) == Some(syntax::PARENTHESIZED_EXPRESSION) =>
            {
                self.passes_its_tag_on(parent)
            }
            Taken::Passed(parent) => self
                .copy_answer(parent)
                .is_some_and(|answer| answer.stored == HirType::Erased),
            Taken::Held(slot, suffix) => self
                .kept
                .at(slot, &suffix)
                .is_some_and(|held| held.stored == HirType::Erased),
            Taken::Read => false,
        }
    }
}

enum Taken {
    Passed(NodeId),
    Held(Slot, String),
    Read,
}

/// The bodies the program lowers, as the copies their nodes are read in.
struct Contexts {
    copies: Vec<Copy>,
    /// The copies of each declaration, and whether it is also lowered as it is
    /// written.
    of: FxHashMap<NodeId, (Vec<usize>, bool)>,
}

/// The program as it is written, which [`Contexts::copies`] holds first.
const WRITTEN: usize = 0;

impl Contexts {
    fn written() -> Self {
        Self {
            copies: vec![Copy::default()],
            of: FxHashMap::default(),
        }
    }

    fn of_the_program(shared: &Shared) -> Self {
        let mut contexts = Self::written();
        for copy in &shared.class_copies {
            contexts.add(copy.declaration, copy.context(), false);
        }
        for (declaration, copies) in &shared.structural.copies {
            for (retyped, suffix) in copies {
                let copy = Copy {
                    retyped: retyped.clone(),
                    suffix: suffix.clone(),
                    ..Copy::default()
                };
                let written = shared.structural.lowers_as_declared(*declaration);
                contexts.add(*declaration, copy, written);
            }
        }
        contexts
    }

    fn add(&mut self, declaration: NodeId, copy: Copy, written: bool) {
        let at = self.copies.len();
        self.copies.push(copy);
        let (copies, as_written) = self.of.entry(declaration).or_insert((Vec::new(), written));
        copies.push(at);
        *as_written &= written;
    }

    /// The copies `node` is lowered in.
    fn containing(&self, snapshot: &LoweringSnapshot<'_>, node: NodeId) -> Vec<usize> {
        let mut found = Vec::new();
        let mut written = true;
        let mut at = Some(node);
        while let Some(node) = at {
            if let Some((copies, as_written)) = self.of.get(&node) {
                found.extend(copies);
                written &= as_written;
            }
            at = walk::parent(snapshot, node);
        }
        if written {
            found.push(WRITTEN);
        }
        found
    }
}

/// The walk from each `x && y` along what holds its value, to a fixed point.
struct Settling<'p, 'a, 'b> {
    snapshot: &'a LoweringSnapshot<'a>,
    contexts: &'p Contexts,
    build: &'p dyn Fn(&Copy) -> FuncBuilder<'b>,
    kept: Rc<Kept>,
    functions: std::cell::OnceCell<Functions>,
    calls: std::cell::OnceCell<FxHashMap<NodeId, Vec<NodeId>>>,
}

impl<'p, 'a, 'b> Settling<'p, 'a, 'b> {
    fn new(
        snapshot: &'a LoweringSnapshot<'a>,
        contexts: &'p Contexts,
        kept: Kept,
        build: &'p dyn Fn(&Copy) -> FuncBuilder<'b>,
    ) -> Self {
        Self {
            snapshot,
            contexts,
            build,
            kept: Rc::new(kept),
            functions: std::cell::OnceCell::new(),
            calls: std::cell::OnceCell::new(),
        }
    }

    fn builder(&self, context: usize) -> FuncBuilder<'b> {
        let mut builder = (self.build)(&self.contexts.copies[context]);
        builder.kept = Rc::clone(&self.kept);
        builder
    }

    /// What every slot holds, and each expression found to answer more than
    /// its type.
    fn run(mut self) -> (Rc<Kept>, FxHashSet<NodeId>) {
        let mut answered = FxHashSet::default();
        let mut pending: Vec<(usize, NodeId)> = self
            .snapshot
            .ands_of_a_parameter()
            .iter()
            .flat_map(|&node| self.reading(node))
            .collect();
        while !pending.is_empty() {
            // By copy, so that one builder answers for each.
            pending.sort_unstable_by_key(|(context, node)| (*context, node.0));
            pending.dedup();
            let flows = self.flows(std::mem::take(&mut pending), &mut answered);
            for (slot, suffix, held) in self.settled(flows) {
                if Rc::make_mut(&mut self.kept).put(slot, suffix, held) {
                    let readers = match slot {
                        Slot::Name(symbol) => self.snapshot.mentions_of(symbol),
                        Slot::Result(function) => self
                            .calls_by_callee()
                            .get(&function)
                            .map_or(&[][..], Vec::as_slice),
                    };
                    pending.extend(readers.iter().flat_map(|&at| self.reading(at)));
                }
            }
        }
        (self.kept, answered)
    }

    fn reading(&self, node: NodeId) -> impl Iterator<Item = (usize, NodeId)> + use<'p, 'a, 'b> {
        self.contexts
            .containing(self.snapshot, node)
            .into_iter()
            .map(move |context| (context, node))
    }

    /// What each pending expression answers, at the slot its value reaches.
    fn flows(
        &self,
        pending: Vec<(usize, NodeId)>,
        answered: &mut FxHashSet<NodeId>,
    ) -> Vec<(Slot, String, Flow)> {
        let mut found = Vec::new();
        let mut builder: Option<(usize, FuncBuilder<'b>)> = None;
        for (context, mut node) in pending {
            if builder.as_ref().is_none_or(|(at, _)| *at != context) {
                builder = Some((context, self.builder(context)));
            }
            let Some((_, builder)) = &builder else {
                continue;
            };
            while let Some(flow) = builder.copy_answer(node).and_then(|answer| answer.kept) {
                answered.insert(node);
                match builder.taken_by(node) {
                    Taken::Passed(parent) => node = parent,
                    Taken::Held(slot, suffix) => {
                        found.push((slot, suffix, flow));
                        break;
                    }
                    Taken::Read => break,
                }
            }
        }
        found
    }

    /// Each slot's answer with the flows that reached it, asked in the copy
    /// the slot belongs to.
    fn settled(&self, flows: Vec<(Slot, String, Flow)>) -> Vec<(Slot, String, Held)> {
        let mut joined: Vec<(Slot, String, Flow)> = Vec::new();
        for (slot, suffix, flow) in flows {
            match joined
                .iter_mut()
                .find(|(at, copy, _)| *at == slot && *copy == suffix)
            {
                Some((_, _, had)) => *had = had.and(flow),
                None => joined.push((slot, suffix, flow)),
            }
        }
        joined
            .into_iter()
            .filter_map(|(slot, suffix, flow)| {
                let flow = self
                    .kept
                    .at(slot, &suffix)
                    .map_or(flow, |held| held.flow.and(flow));
                let held = self.slot_holding(slot, &suffix, flow)?;
                Some((slot, suffix, held))
            })
            .collect()
    }

    fn slot_holding(&self, slot: Slot, suffix: &str, mut flow: Flow) -> Option<Held> {
        let declaration = match slot {
            Slot::Name(symbol) => *self
                .snapshot
                .symbols
                .get(symbol.0 as usize)?
                .declarations
                .first()?,
            Slot::Result(function) => function,
        };
        let context = self
            .contexts
            .containing(self.snapshot, declaration)
            .into_iter()
            .find(|&at| self.contexts.copies[at].suffix == suffix)?;
        let builder = self.builder(context);
        let (typed, claimed) = match slot {
            Slot::Name(symbol) => {
                let name = builder.name_node(declaration)?;
                // A default takes the place of an `undefined`.
                flow.undefined &= builder.kind_of(declaration) != Some(syntax::PARAMETER)
                    || builder.default_of(declaration).is_none();
                if builder.is_evolving(symbol.0) {
                    (builder.evolving_storage(symbol.0), None)
                } else {
                    (
                        builder.type_of(name),
                        self.snapshot.node_types.get(&name).copied(),
                    )
                }
            }
            Slot::Result(function) => (
                builder.declared_return(function),
                builder.declared_result_type(function),
            ),
        };
        let held = builder.held(typed.clone(), claimed, flow)?;
        if held.stored != HirType::Erased
            || typed == Some(HirType::Erased)
            || self.can_be_tagged(&builder, slot, declaration)
        {
            return Some(held);
        }
        // Its readers outside this rule have the type's own representation. A
        // pointer still has room for an absence.
        typed
            .filter(HirType::is_managed)
            .map(|stored| Held { stored, flow })
    }

    /// Whether every write and read of the slot is one this rule types.
    fn can_be_tagged(&self, builder: &FuncBuilder<'_>, slot: Slot, declaration: NodeId) -> bool {
        match slot {
            Slot::Result(function) => self.functions(builder).is_only_called(builder, function),
            Slot::Name(symbol) => {
                let Some(record) = self.snapshot.symbols.get(symbol.0 as usize) else {
                    return false;
                };
                if record.declarations.len() != 1 {
                    return false;
                }
                match builder.kind_of(declaration) {
                    Some(syntax::VARIABLE_DECLARATION) if builder.is_module_scope(declaration) => {
                        builder.module.variables.contains_key(&symbol.0)
                            && builder.module.deferred.contains_key(&symbol.0)
                            && !super::module_bindings::published_binding(
                                builder,
                                &mut None,
                                declaration,
                                symbol,
                            )
                    }
                    Some(syntax::VARIABLE_DECLARATION) => {
                        builder.view_binding_storage(symbol.0).is_none()
                    }
                    Some(syntax::PARAMETER) => self.is_a_plain_parameter(builder, declaration),
                    _ => false,
                }
            }
        }
    }

    fn is_a_plain_parameter(&self, builder: &FuncBuilder<'_>, parameter: NodeId) -> bool {
        let Some(function) = builder.syntactic_parent(parameter) else {
            return false;
        };
        let plain = builder.default_of(parameter).is_none()
            && !builder.children(parameter).into_iter().any(|child| {
                matches!(
                    builder.kind_of(child),
                    Some(syntax::DOT_DOT_DOT_TOKEN | syntax::QUESTION_TOKEN)
                )
            });
        plain
            && self.functions(builder).is_only_called(builder, function)
            && self
                .calls_by_callee()
                .get(&function)
                .into_iter()
                .flatten()
                .all(|&call| {
                    builder
                        .arguments_of(call)
                        .iter()
                        .all(|&at| builder.kind_of(at) != Some(syntax::SPREAD_ELEMENT))
                })
    }

    fn functions(&self, builder: &FuncBuilder<'_>) -> &Functions {
        self.functions.get_or_init(|| Functions::collect(builder))
    }

    fn calls_by_callee(&self) -> &FxHashMap<NodeId, Vec<NodeId>> {
        self.calls.get_or_init(|| {
            let mut calls: FxHashMap<NodeId, Vec<NodeId>> = FxHashMap::default();
            for (&call, target) in &self.snapshot.call_targets {
                if let Some(callee) = target.callee {
                    calls
                        .entry(self.snapshot.implementation_of(callee))
                        .or_default()
                        .push(call);
                }
            }
            calls
        })
    }
}

/// Settle what each slot of the program holds, once its copies are known, and
/// give the module bindings that need a tag one.
pub(super) fn settle(shared: &mut Shared, snapshot: &LoweringSnapshot<'_>) {
    if snapshot.ands_of_a_parameter().is_empty() {
        return;
    }
    let contexts = Contexts::of_the_program(shared);
    let kept = {
        let shared = &*shared;
        let build = |copy: &Copy| shared.builder(snapshot, super::no_foreign(), copy.clone());
        Settling::new(snapshot, &contexts, Kept::default(), &build)
            .run()
            .0
    };
    for (slot, copies) in &kept.slots {
        let Slot::Name(symbol) = slot else {
            continue;
        };
        let tagged = copies
            .iter()
            .any(|(copy, held)| copy.is_empty() && held.stored == HirType::Erased);
        if tagged && let Some(&global) = shared.module.variables.get(&symbol.0) {
            let global = global as usize;
            shared.module.types[global] = HirType::Erased;
            shared.module.globals[global].ty = HirType::Erased;
        }
    }
    shared.kept = kept;
}
