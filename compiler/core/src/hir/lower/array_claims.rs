//! Array types that some conversion gives an array of another kind.
//!
//! A slot declared `number[] | null` holds what was stored there, and storing
//! asks nothing where the types agree. So a read of it finds a `number[]`,
//! unless the program somewhere gave an array that type without looking: an
//! `any` put in the slot, an `any[]` used as a `(number[] | null)[]`, or a
//! `(string[] | null)[]` written to through an `unknown[]`.
//!
//! [`collect`] walks the two types of each such conversion together and answers
//! the array types they claim. [`erased_arrays`](crate::hir::erased_arrays)
//! checks a read of a claimed one where an array of another kind can arrive. A
//! program with no such conversion claims none, and its reads are the code they
//! would be without the question.
//!
//! | A conversion | What it claims |
//! |---|---|
//! | an `any` or `unknown` to a type | every array type inside it |
//! | an array to a union that holds it as it is, and names no array of its slots (`number[]` to `(number \| string)[] \| null`) | the union's arrays |
//! | an array to one of other slots (`any[]` to `string[]`) | the second |
//! | between containers, arrays, objects or tuples | the same of what they hold, in both directions, since either name can write |
//! | between functions, or a method and the one it overrides | the same of each parameter, backwards, and of the result |
//! | a call of a type guard | what the value given it, taken for what it narrows to, claims |
//! | a container to an `any` or `unknown` | the arrays it holds, where the program also reads a container out of one |
//! | an object to a type without one of its members, and later to a type that names it again | the same of that member's two types |
//! | a value written in a form [`places`] does not know | every array type |

use nts_semantic_schema::{
    IndexSignature, LiteralValue, PropertyKey, PropertyRecord, SignatureId, TypeRecord,
};
use rustc_hash::{FxHashMap, FxHashSet};

mod places;

use places::Given;

use super::{FuncBuilder, HirType, ManagedType, NodeId, OpKind, TypeId, TypeKind, syntax};
use crate::hir::Program;
use crate::hir::erased_arrays::{ClaimedArrays, array_element, same_slots};

/// Say which arrays the program claims, where it reads one out of an erased
/// value at all.
pub(super) fn settle(program: &mut Program, probe: &FuncBuilder<'_>) {
    let asked = program.funcs.iter().any(|func| {
        func.values.iter().any(|op| {
            matches!(op.kind, OpKind::Unerase { .. })
                && array_element(&op.ty).is_some_and(|element| *element != HirType::Erased)
        })
    });
    if asked {
        program.claimed_arrays = collect(probe);
    }
}

fn collect(probe: &FuncBuilder<'_>) -> ClaimedArrays {
    let mut walk = Conversions {
        probe,
        waiting: Vec::new(),
        compared: FxHashSet::default(),
        claimed: Claims::default(),
        escaped: Claims::default(),
        entered: false,
        unknown_objects: false,
        unsaid: FxHashMap::default(),
    };
    for at in (0..=u32::MAX).take(probe.snapshot.nodes.len()) {
        walk.node(NodeId(at));
        walk.finish();
        // Nothing more can be claimed.
        if walk.claimed.every {
            return ClaimedArrays::Every;
        }
    }
    for (&ty, bases) in &probe.snapshot.base_types {
        for &base in bases {
            walk.waiting.push(Step::Compare(ty, base));
        }
    }
    for (&call, target) in &probe.snapshot.call_targets {
        walk.called(call, target.signature);
    }
    walk.said_again();
    let mut claimed = walk.claimed;
    if walk.entered {
        claimed.every |= walk.escaped.every;
        claimed.elements.extend(walk.escaped.elements);
    }
    if claimed.every {
        ClaimedArrays::Every
    } else {
        ClaimedArrays::Of(claimed.elements)
    }
}

/// The element types of some arrays, and the types they were found in.
#[derive(Default)]
struct Claims {
    elements: Vec<HirType>,
    /// One of them is not known here: a type parameter's.
    every: bool,
    within: FxHashSet<TypeId>,
}

#[derive(Clone, Copy)]
enum Step {
    /// A value typed the first is given the second.
    Compare(TypeId, TypeId),
    /// A value the program knows nothing of is given the type.
    Trust(TypeId),
    /// A value of the type is given a name that says nothing of it.
    Escape(TypeId),
}

/// The types of the members of one name which a conversion lost, and found.
#[derive(Default)]
struct Unsaid {
    kept: FxHashSet<TypeId>,
    said: FxHashSet<TypeId>,
}

/// The walk of each conversion's two types together, once per pair.
struct Conversions<'p, 's> {
    probe: &'p FuncBuilder<'s>,
    waiting: Vec<Step>,
    compared: FxHashSet<(TypeId, TypeId)>,
    claimed: Claims,
    escaped: Claims,
    /// Some value typed `any` or `unknown` is used as a container, so what
    /// escaped into one can be written to.
    entered: bool,
    /// Some value the program knows nothing of is given an object's type, and
    /// may have members that type does not say.
    unknown_objects: bool,
    unsaid: FxHashMap<&'s PropertyKey, Unsaid>,
}

/// A type which says nothing of the value it is given.
const fn is_open(kind: &TypeKind) -> bool {
    matches!(
        kind,
        TypeKind::Any
            | TypeKind::Unknown
            | TypeKind::Evolving
            | TypeKind::NonPrimitive
            | TypeKind::Conditional { .. }
            | TypeKind::IndexedAccess { .. }
            | TypeKind::Unsupported { .. }
    )
}

/// Whether `kind` is a keyword, punctuation or a part of a declaration, which
/// have no value of their own.
const fn is_word(kind: u16) -> bool {
    (kind > syntax::NO_SUBSTITUTION_TEMPLATE_LITERAL && kind < syntax::IDENTIFIER)
        || (kind > syntax::PRIVATE_IDENTIFIER
            && kind < syntax::TYPE_LITERAL
            && kind != syntax::THIS_KEYWORD)
}

/// A type no value of which is or holds an array.
const fn holds_nothing(kind: &TypeKind) -> bool {
    matches!(
        kind,
        TypeKind::Never
            | TypeKind::Void
            | TypeKind::Undefined
            | TypeKind::Null
            | TypeKind::Boolean
            | TypeKind::Number
            | TypeKind::BigInt
            | TypeKind::String
            | TypeKind::Symbol
            | TypeKind::UniqueSymbol
            | TypeKind::Literal(_)
            | TypeKind::KeyOf(_)
            | TypeKind::TemplateLiteral { .. }
    )
}

impl<'s> Conversions<'_, 's> {
    fn kind(&self, ty: TypeId) -> Option<&'s TypeKind> {
        let record: &'s TypeRecord = self.probe.snapshot.types.get(ty.0 as usize)?;
        Some(&record.kind)
    }

    fn arguments(&self, ty: TypeId) -> &'s [TypeId] {
        self.probe
            .snapshot
            .type_arguments
            .get(&ty)
            .map_or(&[], Vec::as_slice)
    }

    fn typed(&self, node: NodeId) -> Option<TypeId> {
        self.probe.snapshot.node_types.get(&node).copied()
    }

    /// The conversion the expression `node` goes through where it is written.
    fn node(&mut self, node: NodeId) {
        let probe = self.probe;
        let Some(kind) = probe.kind_of(node).filter(|&kind| !is_word(kind)) else {
            return;
        };
        match kind {
            syntax::BINARY_EXPRESSION if self.answers_an_operand(node) => return,
            syntax::SPREAD_ELEMENT => return self.spread(node),
            syntax::FOR_OF_STATEMENT => return self.walk(node),
            _ => {}
        }
        let Some((from, held)) = self
            .typed(node)
            .and_then(|from| Some((from, self.kind(from)?)))
            .filter(|(_, held)| !holds_nothing(held))
        else {
            return;
        };
        match kind {
            // The first two answer an operand, which is asked for itself. The
            // literal is built as what it is written for, element by element.
            syntax::PARENTHESIZED_EXPRESSION
            | syntax::CONDITIONAL_EXPRESSION
            | syntax::ARRAY_LITERAL_EXPRESSION => return,
            syntax::OBJECT_LITERAL_EXPRESSION
                if probe
                    .children(node)
                    .iter()
                    .all(|&part| probe.kind_of(part) == Some(syntax::PROPERTY_ASSIGNMENT)) =>
            {
                return;
            }
            syntax::TYPE_ASSERTION_EXPRESSION => {
                let operand = probe.children(node).last().and_then(|&at| self.typed(at));
                self.waiting
                    .extend(operand.map(|operand| Step::Compare(operand, from)));
            }
            // A member of an `any` is an `any`, read out of whatever it holds.
            syntax::PROPERTY_ACCESS_EXPRESSION | syntax::ELEMENT_ACCESS_EXPRESSION
                if matches!(held, TypeKind::Any) =>
            {
                let receiver = probe.children(node).first().and_then(|&at| self.typed(at));
                self.entered |= receiver
                    .and_then(|ty| self.kind(ty))
                    .is_some_and(|kind| matches!(kind, TypeKind::Any));
            }
            syntax::CALL_EXPRESSION if matches!(held, TypeKind::Any) => {
                if self.is_new_dictionary(node) {
                    return;
                }
                self.entered |= !probe.snapshot.call_targets.contains_key(&node);
            }
            _ => {}
        }
        self.give(from, held, node);
    }

    /// The value of `node`, typed `from`, goes where it is written.
    fn give(&mut self, from: TypeId, held: &'s TypeKind, node: NodeId) {
        match self.given(node, 0) {
            Given::To(places) => {
                let steps = places.into_iter().map(|to| Step::Compare(from, to));
                self.waiting.extend(steps);
            }
            Given::Nowhere => {}
            Given::Open => self.escape(from, held),
            Given::Unknown => self.claimed.every = true,
        }
    }

    /// `for (target of list)`, which stores each element in its target.
    fn walk(&mut self, statement: NodeId) {
        let probe = self.probe;
        let parts: Vec<NodeId> = probe
            .children(statement)
            .into_iter()
            .filter(|&part| probe.kind_of(part).is_some_and(|kind| !is_word(kind)))
            .collect();
        if let [target, list, ..] = parts[..]
            && probe.kind_of(target) != Some(syntax::VARIABLE_DECLARATION_LIST)
        {
            let element = self.typed(list).and_then(|list| self.iterated(list));
            self.pattern(target, element);
        }
    }

    /// Whether the binary expression `node` answers one of its operands, which
    /// is asked for itself. An assignment to a pattern is taken apart here.
    fn answers_an_operand(&mut self, node: NodeId) -> bool {
        let probe = self.probe;
        let [target, operator, source] = probe.children(node)[..] else {
            return false;
        };
        match probe.kind_of(operator) {
            Some(syntax::EQUALS_TOKEN) => {
                if self.is_pattern(target) {
                    self.pattern(target, self.typed(source));
                }
                false
            }
            Some(syntax::INSTANCEOF_KEYWORD) => {
                self.entered = true;
                false
            }
            operator => matches!(
                operator,
                Some(
                    syntax::BAR_BAR_TOKEN
                        | syntax::QUESTION_QUESTION_TOKEN
                        | syntax::AMPERSAND_AMPERSAND_TOKEN
                        | syntax::COMMA_TOKEN,
                )
            ),
        }
    }

    /// What a call says of the value it is a method of, and a type guard of the
    /// one it is asked about. The signature does not say which argument that is,
    /// so each is asked for.
    fn called(&mut self, call: NodeId, signature: SignatureId) {
        let probe = self.probe;
        let Some(signature) = probe.snapshot.signatures.get(signature.0 as usize) else {
            return;
        };
        let predicate = signature.type_predicate.as_ref();
        let narrowed = predicate.and_then(|predicate| predicate.narrowed_to);
        if narrowed.or(signature.this_type).is_none() {
            return;
        }
        let Some(site) = probe.invocation(call) else {
            return;
        };
        let receiver = probe
            .member_access(site.callee)
            .and_then(|(object, _)| self.typed(object));
        // `f.call(null, v)` takes `f` for a function of what it is given.
        if let Some((from, to)) = receiver.zip(signature.this_type) {
            self.waiting.push(Step::Compare(from, to));
        }
        if let Some(narrowed) = narrowed {
            let given = site.arguments(probe).into_iter();
            let given: Vec<TypeId> = given.filter_map(|given| self.typed(given)).collect();
            self.waiting.extend(
                given
                    .into_iter()
                    .chain(receiver)
                    .map(|from| Step::Compare(from, narrowed)),
            );
        }
    }

    /// `Object.create(null)` answers `any`, and is built as the dictionary it is
    /// written for.
    fn is_new_dictionary(&self, node: NodeId) -> bool {
        self.probe
            .call_site(node)
            .and_then(|site| self.probe.builtin_global_member(site.callee))
            .is_some_and(|(global, member)| global.name == "Object" && member == "create")
    }

    /// What `...list` supplies: the elements of an array literal, or of the
    /// parameters it is spread over.
    fn spread(&mut self, node: NodeId) {
        let probe = self.probe;
        let given = probe.children(node).first().and_then(|&at| self.typed(at));
        let Some((given, parent)) = given.zip(probe.syntactic_parent(node)) else {
            return;
        };
        // Positions are elements to whatever takes them.
        let parts: Vec<Option<TypeId>> = match self.kind(given) {
            Some(TypeKind::Tuple(tuple)) => tuple.elements.iter().copied().map(Some).collect(),
            _ => vec![self.iterated(given)],
        };
        let places = if probe.invocation(parent).is_none() {
            // An element of a literal goes where any other of it does.
            match self.given(node, 0) {
                Given::To(places) => places,
                Given::Nowhere => return,
                Given::Open => return self.waiting.push(Step::Escape(given)),
                Given::Unknown => return self.claimed.every = true,
            }
        } else {
            let signature = probe
                .snapshot
                .call_targets
                .get(&parent)
                .and_then(|target| probe.snapshot.signatures.get(target.signature.0 as usize));
            let Some(signature) = signature else {
                self.entered = true;
                return self.waiting.push(Step::Escape(given));
            };
            let parameters = signature.parameters.iter();
            parameters
                .flat_map(|parameter| self.taken(parameter))
                .collect()
        };
        for to in places {
            self.waiting.extend(parts.iter().map(|part| match *part {
                Some(part) => Step::Compare(part, to),
                None => Step::Trust(to),
            }));
        }
    }

    fn finish(&mut self) {
        while let Some(step) = self.waiting.pop() {
            match step {
                Step::Compare(from, to) => self.compare(from, to),
                Step::Trust(ty) => self.gather(ty, false),
                Step::Escape(ty) => self.gather(ty, true),
            }
        }
    }

    fn compare(&mut self, from: TypeId, to: TypeId) {
        if from == to || !self.compared.insert((from, to)) {
            return;
        }
        let (Some(given), Some(wanted)) = (self.kind(from), self.kind(to)) else {
            return;
        };
        if holds_nothing(given) || holds_nothing(wanted) {
            return;
        }
        match given {
            _ if is_open(given) => return self.waiting.push(Step::Trust(to)),
            TypeKind::TypeParameter {
                constraint: Some(constraint),
                ..
            } if !is_open(wanted) => {
                return self.waiting.push(Step::Compare(*constraint, to));
            }
            TypeKind::Union(members) | TypeKind::Intersection(members) if !is_open(wanted) => {
                let kept: &[TypeId] = match wanted {
                    TypeKind::Union(kept) => kept,
                    _ => &[],
                };
                let steps = members
                    .iter()
                    .filter(|member| !kept.contains(member))
                    .map(|&member| Step::Compare(member, to));
                return self.waiting.extend(steps);
            }
            _ => {}
        }
        match wanted {
            _ if is_open(wanted) => self.escape(from, given),
            TypeKind::Union(members) => self.given_a_union(from, given, to, members),
            TypeKind::Intersection(members) => {
                let steps = members.iter().map(|&member| Step::Compare(from, member));
                self.waiting.extend(steps);
            }
            TypeKind::Array(element) => match given {
                TypeKind::Array(held) => self.arrays(*held, *element),
                TypeKind::Tuple(tuple) => {
                    for &held in &tuple.elements {
                        self.slot(held, *element);
                    }
                }
                _ => {
                    if let Some(held) = self.iterated(from) {
                        self.slot(held, *element);
                    }
                }
            },
            TypeKind::Tuple(tuple) => match given {
                TypeKind::Tuple(held) => {
                    for (&held, &position) in held.elements.iter().zip(&tuple.elements) {
                        self.slot(held, position);
                    }
                }
                TypeKind::Array(held) => {
                    for &position in &tuple.elements {
                        self.slot(*held, position);
                    }
                }
                _ => {}
            },
            TypeKind::Function(wanted) => {
                if let TypeKind::Function(given) = given {
                    self.functions(*given, *wanted);
                }
            }
            _ => self.held(from, given, to, wanted),
        }
    }

    /// An array given a name that says nothing of it is read back by its own
    /// slots, which a read of it checks. What its slots hold is not.
    fn escape(&mut self, from: TypeId, given: &'s TypeKind) {
        match given {
            TypeKind::Union(members) => {
                for &member in members {
                    if let Some(kind) = self.kind(member) {
                        self.escape(member, kind);
                    }
                }
            }
            TypeKind::Array(element) => self.waiting.push(Step::Escape(*element)),
            TypeKind::Tuple(tuple) => {
                let held = tuple.elements.iter().map(|&element| Step::Escape(element));
                self.waiting.extend(held);
            }
            _ => self.waiting.push(Step::Escape(from)),
        }
    }

    /// A value given a union keeps its own representation, whichever member it
    /// is taken for.
    fn given_a_union(&mut self, from: TypeId, given: &TypeKind, to: TypeId, members: &[TypeId]) {
        if members.contains(&from) {
            return;
        }
        let is_array =
            |kind: Option<&TypeKind>| matches!(kind, Some(TypeKind::Array(_) | TypeKind::Tuple(_)));
        if !is_array(Some(given)) {
            let likely = members
                .iter()
                .filter(|&&member| self.can_be(given, member))
                .map(|&member| Step::Compare(from, member))
                .collect::<Vec<_>>();
            return self.waiting.extend(likely);
        }
        let arrays: Vec<TypeId> = members
            .iter()
            .copied()
            .filter(|&member| is_array(self.kind(member)))
            .collect();
        let own = self.probe.represent(from);
        let alike: Vec<TypeId> = arrays
            .iter()
            .copied()
            .filter(|&member| own.is_some() && self.probe.represent(member) == own)
            .collect();
        // Held as a pointer that may be null, it is converted as an array is.
        if !alike.is_empty() || self.probe.represent(to) != Some(HirType::Erased) {
            let taken = if alike.is_empty() { arrays } else { alike };
            let steps = taken.into_iter().map(|member| Step::Compare(from, member));
            return self.waiting.extend(steps);
        }
        self.waiting.extend(arrays.into_iter().map(Step::Trust));
    }

    /// Whether an object typed `given` can be the union member `member`, by
    /// what both say of the properties they share.
    fn can_be(&self, given: &TypeKind, member: TypeId) -> bool {
        let (TypeKind::Object { properties: have }, Some(TypeKind::Object { properties })) =
            (given, self.kind(member))
        else {
            return true;
        };
        properties.iter().all(|wanted| {
            match have.iter().find(|property| property.name == wanted.name) {
                Some(property) => !self.differ(property.ty, wanted.ty),
                None => wanted.optional,
            }
        })
    }

    /// Whether two literal types are two values.
    fn differ(&self, one: TypeId, other: TypeId) -> bool {
        let literal = |ty| match self.kind(ty) {
            Some(TypeKind::Literal(value)) => Some(value),
            _ => None,
        };
        let pair: Option<(&LiteralValue, &LiteralValue)> = literal(one).zip(literal(other));
        pair.is_some_and(|(one, other)| one != other)
    }

    /// An `any[]` narrowed out of an `unknown` is given the name `string[]`
    /// with no look at what it holds. Nothing is kept as a `never[]`: a literal
    /// typed one is built as what it is written for.
    fn arrays(&mut self, held: TypeId, named: TypeId) {
        let probe = self.probe;
        let is_never = |ty| matches!(self.kind(ty), Some(TypeKind::Never));
        if is_never(held) || is_never(named) {
            return;
        }
        if let (Some(have), Some(want)) = (probe.represent(held), probe.represent(named))
            && !same_slots(&have, &want)
        {
            self.claim(Some(want), false);
        }
        self.slot(held, named);
    }

    /// A mutable slot typed `held` which has the name `named` too: either can
    /// write what the other reads.
    fn slot(&mut self, held: TypeId, named: TypeId) {
        self.waiting.push(Step::Compare(held, named));
        let same = || {
            let represent = |ty| self.probe.represent(ty);
            represent(held).is_none_or(|one| represent(named).is_none_or(|other| one == other))
        };
        if held != named && same() {
            self.waiting.push(Step::Compare(named, held));
        }
    }

    fn functions(&mut self, given: SignatureId, wanted: SignatureId) {
        let signatures = &self.probe.snapshot.signatures;
        let (Some(given), Some(wanted)) = (
            signatures.get(given.0 as usize),
            signatures.get(wanted.0 as usize),
        ) else {
            return;
        };
        self.waiting
            .push(Step::Compare(given.return_type, wanted.return_type));
        let at = |parameters: &'s [nts_semantic_schema::ParameterRecord], index: usize| {
            let parameter = parameters.get(index).or_else(|| parameters.last())?;
            match self.kind(parameter.ty) {
                Some(&TypeKind::Array(element)) if parameter.rest => Some(element),
                _ if index < parameters.len() => Some(parameter.ty),
                _ => None,
            }
        };
        let count = given.parameters.len().max(wanted.parameters.len());
        let steps: Vec<Step> = (0..count)
            .filter_map(|index| {
                let taken = at(&given.parameters, index)?;
                Some(Step::Compare(at(&wanted.parameters, index)?, taken))
            })
            .collect();
        self.waiting.extend(steps);
    }

    fn entries(&self, ty: TypeId) -> &'s [IndexSignature] {
        self.probe
            .snapshot
            .index_signatures
            .get(&ty)
            .map_or(&[], Vec::as_slice)
    }

    /// Two types that keep other values: a `Map`, a `Promise`, an object.
    fn held(&mut self, from: TypeId, given: &'s TypeKind, to: TypeId, wanted: &'s TypeKind) {
        let (have, want) = (self.arguments(from), self.arguments(to));
        if !have.is_empty() && have.len() == want.len() {
            for (&held, &named) in have.iter().zip(want) {
                self.slot(held, named);
            }
            return;
        }
        let (kept, indexed) = (self.entries(from), self.entries(to));
        for index in indexed {
            for held in kept {
                self.slot(held.value, index.value);
            }
        }
        // A list taken as an `Iterable`, or as another of its kind.
        let parts = match given {
            TypeKind::Tuple(tuple) => tuple.elements.clone(),
            _ => self.iterated(from).into_iter().collect(),
        };
        let named = self.iterated(to);
        for &part in &parts {
            for named in named
                .into_iter()
                .chain(indexed.iter().map(|index| index.value))
            {
                self.slot(part, named);
            }
        }
        if let (&[key, value], Some(named)) = (have, named) {
            // A `Map` as what it iterates, which is a pair of its two.
            match self.kind(named) {
                Some(TypeKind::Tuple(pair)) if pair.elements.len() == 2 => {
                    self.slot(key, pair.elements[0]);
                    self.slot(value, pair.elements[1]);
                }
                _ => self.waiting.push(Step::Trust(named)),
            }
        }
        let (TypeKind::Object { properties: have }, TypeKind::Object { properties: want }) =
            (given, wanted)
        else {
            return;
        };
        for index in indexed {
            for property in have {
                self.slot(property.ty, index.value);
            }
        }
        for wanted in want {
            match have.iter().find(|property| property.name == wanted.name) {
                Some(property) => self.property(property, wanted),
                None => self.unsaid(wanted, |members| &mut members.said),
            }
        }
        for held in have {
            if !want.iter().any(|property| property.name == held.name) {
                self.unsaid(held, |members| &mut members.kept);
            }
        }
    }

    /// A member that one of two types of an object says nothing of.
    fn unsaid(
        &mut self,
        member: &'s PropertyRecord,
        side: impl Fn(&mut Unsaid) -> &mut FxHashSet<TypeId>,
    ) {
        if !self.kind(member.ty).is_none_or(holds_nothing) {
            side(self.unsaid.entry(&member.name).or_default()).insert(member.ty);
        }
    }

    /// A member a name did not say, and a later name says again, is what was
    /// kept under the first.
    fn said_again(&mut self) {
        loop {
            self.finish();
            let before = self.compared.len();
            for members in self.unsaid.values() {
                for &named in &members.said {
                    let kept = members.kept.iter();
                    self.waiting
                        .extend(kept.map(|&held| Step::Compare(held, named)));
                    if self.unknown_objects {
                        self.waiting.push(Step::Trust(named));
                    }
                }
            }
            self.finish();
            if self.compared.len() == before {
                return;
            }
        }
    }

    fn property(&mut self, held: &PropertyRecord, named: &PropertyRecord) {
        let is_method = matches!(self.kind(named.ty), Some(TypeKind::Function(_)));
        if named.readonly || is_method {
            self.waiting.push(Step::Compare(held.ty, named.ty));
        } else {
            self.slot(held.ty, named.ty);
        }
    }

    /// Every array type inside `ty`, for a value given `ty` without a look, or
    /// for one of `ty` that `escaped` into a name which says nothing.
    fn gather(&mut self, ty: TypeId, escaped: bool) {
        let claims = if escaped {
            &mut self.escaped
        } else {
            &mut self.claimed
        };
        if !claims.within.insert(ty) {
            return;
        }
        let Some(kind) = self.kind(ty) else {
            return;
        };
        let arguments = self.arguments(ty);
        self.entered |= !escaped && !arguments.is_empty();
        let onward = |ty: &TypeId| {
            if escaped {
                Step::Escape(*ty)
            } else {
                Step::Trust(*ty)
            }
        };
        self.waiting.extend(arguments.iter().map(onward));
        if let Some(entries) = self.probe.snapshot.index_signatures.get(&ty) {
            self.waiting
                .extend(entries.iter().map(|entry| onward(&entry.value)));
            self.entered |= !escaped;
        }
        match kind {
            TypeKind::Union(members) | TypeKind::Intersection(members) => {
                self.waiting.extend(members.iter().map(onward));
            }
            TypeKind::Array(element) => {
                self.array(*element, escaped);
                self.waiting.push(onward(element));
            }
            TypeKind::Tuple(tuple) => {
                if let Some(HirType::Managed(ManagedType::Array(element))) =
                    self.probe.represent(ty)
                {
                    self.claim(Some(*element), escaped);
                }
                self.waiting.extend(tuple.elements.iter().map(onward));
            }
            TypeKind::Object { properties } => {
                self.unknown_objects |= !escaped;
                let stored = properties
                    .iter()
                    .filter(|property| property.kind.is_stored());
                self.waiting
                    .extend(stored.map(|property| onward(&property.ty)));
            }
            TypeKind::Function(signature) => {
                let signatures = &self.probe.snapshot.signatures;
                if let Some(signature) = signatures.get(signature.0 as usize) {
                    if escaped {
                        // Called by a name that says nothing, it is given
                        // anything.
                        let taken = signature.parameters.iter();
                        self.waiting
                            .extend(taken.map(|parameter| Step::Escape(parameter.ty)));
                    } else {
                        self.waiting.push(Step::Trust(signature.return_type));
                    }
                }
            }
            TypeKind::TypeParameter { is_this: false, .. }
            | TypeKind::Conditional { .. }
            | TypeKind::IndexedAccess { .. } => self.claim(None, escaped),
            _ => {}
        }
    }

    fn array(&mut self, element: TypeId, escaped: bool) {
        if matches!(self.kind(element), Some(TypeKind::Never)) {
            return;
        }
        let held = self.probe.represent(element);
        self.entered |= !escaped && held == Some(HirType::Erased);
        self.claim(held, escaped);
    }

    fn claim(&mut self, element: Option<HirType>, escaped: bool) {
        let claims = if escaped {
            &mut self.escaped
        } else {
            &mut self.claimed
        };
        match element {
            None => claims.every = true,
            Some(element) if claims.elements.contains(&element) => {}
            Some(element) => claims.elements.push(element),
        }
    }
}
