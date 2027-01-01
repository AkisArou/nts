//! Where the value of an expression goes, by where the expression is written.
//!
//! [`FuncBuilder::destination_types`] answers this for a literal's sake, and
//! says nothing where a literal would be built at its own type. Here that
//! nothing has to be told apart: an operand of `+` goes nowhere, and a place not
//! known to this module may be anywhere ([`Given::Unknown`]), which claims every
//! array the program has.

use nts_semantic_schema::{DeclarationModifiers, TypeId, TypeKind};

use super::super::call_site::CallSite;
use super::super::{NodeId, interfaces, syntax};
use super::{Conversions, Step, is_open};

/// Where a value goes.
pub(super) enum Given {
    /// To a place of one of these types.
    To(Vec<TypeId>),
    /// To no place: it is read, tested or dropped.
    Nowhere,
    /// To a name that says nothing of it.
    Open,
    Unknown,
}

/// As deep as an expression is nested in ones that hand its value on.
const DEPTH: u32 = 64;

impl Conversions<'_, '_> {
    /// Where the value of `node` goes.
    pub(super) fn given(&self, node: NodeId, depth: u32) -> Given {
        let probe = self.probe;
        let Some(parent) = probe.operand_parent(node) else {
            return Given::Nowhere;
        };
        if depth > DEPTH {
            return Given::Unknown;
        }
        if let Some(site) = probe.invocation(parent) {
            return self.argument(node, &site);
        }
        let kind = probe.kind_of(parent).unwrap_or_default();
        if kind == syntax::ARRAY_LITERAL_EXPRESSION {
            let siblings = probe.children(parent);
            let at = siblings.iter().position(|&child| child == node);
            let is_spread = |&child: &NodeId| probe.kind_of(child) == Some(syntax::SPREAD_ELEMENT);
            // A spread says no position, for itself and for what follows it.
            let at = at.filter(|&at| !siblings[..=at].iter().any(is_spread));
            return self.inside(parent, depth, |ty| self.elements(ty, at));
        }
        if let Some(types) = probe.destination_types(node, 0)
            && !types.is_empty()
        {
            return Given::To(types);
        }
        match kind {
            syntax::PARENTHESIZED_EXPRESSION | syntax::SATISFIES_EXPRESSION => {
                self.given(parent, depth + 1)
            }
            syntax::CONDITIONAL_EXPRESSION if probe.children(parent).first() != Some(&node) => {
                self.given(parent, depth + 1)
            }
            syntax::BINARY_EXPRESSION => self.operand(parent, node, depth),
            syntax::PROPERTY_ASSIGNMENT => {
                let Some(literal) = probe.syntactic_parent(parent) else {
                    return Given::Unknown;
                };
                let key = probe.children(parent).first().copied();
                let key = key.and_then(|key| probe.property_key(key));
                self.inside(literal, depth, |ty| {
                    let named = key.as_ref().and_then(|key| {
                        interfaces::property(probe.snapshot, ty, key).map(|property| property.ty)
                    });
                    match named {
                        Some(named) => vec![named],
                        None => self.entries(ty).iter().map(|entry| entry.value).collect(),
                    }
                })
            }
            syntax::RETURN_STATEMENT => match probe.enclosing_callable(parent) {
                Some(callable) => self.returned(callable),
                None => Given::Nowhere,
            },
            syntax::ARROW_FUNCTION => self.returned(parent),
            syntax::YIELD_EXPRESSION => self.yielded(parent),
            // One written type which says nothing here says it to the reader
            // of what is written; a name and a default have none.
            syntax::VARIABLE_DECLARATION
            | syntax::PROPERTY_DECLARATION
            | syntax::PARAMETER
            | syntax::BINDING_ELEMENT
            // What an object literal is written with is a member, not a value.
            | syntax::OBJECT_LITERAL_EXPRESSION
            // Asked for with the literal it is in, or the list it spreads.
            | syntax::SHORTHAND_PROPERTY_ASSIGNMENT
            | syntax::SPREAD_ASSIGNMENT
            | syntax::SPREAD_ELEMENT
            | syntax::TYPE_ASSERTION_EXPRESSION
            // Read, or handed on as an expression of its own.
            | syntax::PROPERTY_ACCESS_EXPRESSION
            | syntax::ELEMENT_ACCESS_EXPRESSION
            | syntax::CONDITIONAL_EXPRESSION
            | syntax::NON_NULL_EXPRESSION
            | syntax::AWAIT_EXPRESSION
            | syntax::DELETE_EXPRESSION
            | syntax::TYPE_OF_EXPRESSION
            | syntax::VOID_EXPRESSION
            | syntax::PREFIX_UNARY_EXPRESSION
            | syntax::POSTFIX_UNARY_EXPRESSION
            | syntax::TEMPLATE_SPAN
            | syntax::TEMPLATE_EXPRESSION
            | syntax::META_PROPERTY => Given::Nowhere,
            _ if is_no_expression(kind) => Given::Nowhere,
            _ => Given::Unknown,
        }
    }

    /// What a place inside the literal `outer` is, by what `outer` is given to.
    fn inside(&self, outer: NodeId, depth: u32, place: impl Fn(TypeId) -> Vec<TypeId>) -> Given {
        let types = match self.given(outer, depth + 1) {
            Given::To(types) => types,
            // A target of an assignment, or a literal of its own type.
            other => return other,
        };
        let mut members = Vec::new();
        for ty in types {
            self.members(ty, &mut members);
        }
        let places: Vec<TypeId> = members.iter().copied().flat_map(&place).collect();
        if !places.is_empty() {
            Given::To(places)
        } else if members.iter().any(|&ty| self.kind(ty).is_some_and(is_open)) {
            Given::Open
        } else {
            Given::Unknown
        }
    }

    fn members(&self, ty: TypeId, into: &mut Vec<TypeId>) {
        match self.kind(ty) {
            Some(TypeKind::Union(members)) => {
                for &member in members {
                    self.members(member, into);
                }
            }
            _ => into.push(ty),
        }
    }

    /// What `list` holds at `at`, or anywhere: an array, a tuple or an
    /// `Iterable`.
    fn elements(&self, list: TypeId, at: Option<usize>) -> Vec<TypeId> {
        match self.kind(list) {
            Some(TypeKind::Tuple(tuple)) => match at.and_then(|at| tuple.elements.get(at)) {
                Some(&element) => vec![element],
                None => tuple.elements.clone(),
            },
            _ => self.iterated(list).into_iter().collect(),
        }
    }

    /// What walking `list` gives, where it is one type.
    pub(super) fn iterated(&self, list: TypeId) -> Option<TypeId> {
        match self.kind(list)? {
            &TypeKind::Array(element) => Some(element),
            // An `Iterable`, a `Set`, or a generator with what it returns and
            // takes; a `Map` gives pairs of its two.
            TypeKind::Object { .. } => match self.arguments(list) {
                &[element] | &[element, _, _] => Some(element),
                _ => None,
            },
            _ => None,
        }
    }

    fn operand(&self, binary: NodeId, node: NodeId, depth: u32) -> Given {
        let probe = self.probe;
        let [left, operator, right] = probe.children(binary)[..] else {
            return Given::Unknown;
        };
        let is_right = right == node;
        match probe.kind_of(operator) {
            Some(syntax::BAR_BAR_TOKEN | syntax::QUESTION_QUESTION_TOKEN) => {
                self.given(binary, depth + 1)
            }
            Some(syntax::AMPERSAND_AMPERSAND_TOKEN | syntax::COMMA_TOKEN) if is_right => {
                self.given(binary, depth + 1)
            }
            Some(
                syntax::EQUALS_TOKEN
                | syntax::AMPERSAND_AMPERSAND_EQUALS_TOKEN
                | syntax::BAR_BAR_EQUALS_TOKEN
                | syntax::QUESTION_QUESTION_EQUALS_TOKEN,
            ) if is_right && !self.is_pattern(left) => Given::Unknown,
            _ => Given::Nowhere,
        }
    }

    pub(super) fn is_pattern(&self, target: NodeId) -> bool {
        matches!(
            self.probe.kind_of(target),
            Some(syntax::ARRAY_LITERAL_EXPRESSION | syntax::OBJECT_LITERAL_EXPRESSION)
        )
    }

    /// What `callable` is written to answer.
    fn annotation(&self, callable: NodeId) -> Option<TypeId> {
        let probe = self.probe;
        let written = probe
            .children(callable)
            .into_iter()
            .find(|&child| probe.kind_of(child).is_some_and(syntax::is_type_node))?;
        self.typed(written)
    }

    fn returned(&self, callable: NodeId) -> Given {
        // One with no type written answers its own, and is given as that.
        let Some(written) = self.annotation(callable) else {
            return Given::Nowhere;
        };
        let modifiers = self.probe.node(callable).modifiers;
        let place = if modifiers.contains(DeclarationModifiers::GENERATOR) {
            self.arguments(written).get(1).copied()
        } else if modifiers.contains(DeclarationModifiers::ASYNC) {
            self.arguments(written).first().copied()
        } else {
            Some(written)
        };
        place.map_or(Given::Unknown, |ty| Given::To(vec![ty]))
    }

    fn yielded(&self, expression: NodeId) -> Given {
        let probe = self.probe;
        let written = probe
            .enclosing_callable(expression)
            .and_then(|callable| self.annotation(callable));
        let Some(written) = written else {
            return Given::Nowhere;
        };
        // `yield* list` gives what the list holds, which only a list like the
        // one written says.
        let delegates = probe
            .children(expression)
            .iter()
            .any(|&child| probe.kind_of(child) == Some(syntax::ASTERISK_TOKEN));
        let place = if delegates {
            Some(written)
        } else {
            self.iterated(written)
        };
        place.map_or(Given::Unknown, |ty| Given::To(vec![ty]))
    }

    fn argument(&self, node: NodeId, site: &CallSite) -> Given {
        let probe = self.probe;
        let arguments = site.arguments(probe);
        let Some(at) = arguments.iter().position(|&argument| argument == node) else {
            return Given::Nowhere;
        };
        if let Some(types) = probe.destination_types(node, 0)
            && !types.is_empty()
        {
            return Given::To(types);
        }
        // `Object.assign(target, source)` stores what the source holds.
        let is_assign = probe
            .builtin_global_member(site.callee)
            .is_some_and(|(global, member)| global.name == "Object" && member == "assign");
        if is_assign && at > 0 {
            let target = self.typed(arguments[0]);
            return target.map_or(Given::Unknown, |ty| Given::To(vec![ty]));
        }
        let signature = probe
            .snapshot
            .call_targets
            .get(&site.id)
            .and_then(|target| probe.snapshot.signatures.get(target.signature.0 as usize));
        let Some(signature) = signature else {
            return Given::Open;
        };
        // After a spread it can be any parameter's.
        let places: Vec<TypeId> = signature
            .parameters
            .iter()
            .flat_map(|parameter| self.taken(parameter))
            .collect();
        if places.is_empty() {
            Given::Unknown
        } else {
            Given::To(places)
        }
    }

    /// What one argument for `parameter` is: itself, or an element of a rest.
    pub(super) fn taken(&self, parameter: &nts_semantic_schema::ParameterRecord) -> Vec<TypeId> {
        match self.kind(parameter.ty) {
            Some(&TypeKind::Array(element)) if parameter.rest => vec![element],
            Some(TypeKind::Tuple(tuple)) if parameter.rest => tuple.elements.clone(),
            _ => vec![parameter.ty],
        }
    }

    /// The conversions of an assignment to the pattern `target`, or of
    /// `for (target of list)`: each name in it takes one part of `source`, or
    /// of something not known here.
    pub(super) fn pattern(&mut self, target: NodeId, source: Option<TypeId>) {
        let probe = self.probe;
        let children = probe.children(target);
        match probe.kind_of(target) {
            // Or a name and its default, which is an assignment of its own.
            Some(syntax::PARENTHESIZED_EXPRESSION | syntax::BINARY_EXPRESSION) => {
                if let Some(&name) = children.first() {
                    self.pattern(name, source);
                }
            }
            Some(syntax::ARRAY_LITERAL_EXPRESSION) => {
                for (at, &child) in children.iter().enumerate() {
                    let part = source.and_then(|list| self.elements(list, Some(at)).pop());
                    match probe.kind_of(child) {
                        Some(syntax::OMITTED_EXPRESSION) => {}
                        Some(syntax::SPREAD_ELEMENT) => {
                            if let Some(&rest) = probe.children(child).first() {
                                self.pattern(rest, source);
                            }
                        }
                        _ => self.pattern(child, part),
                    }
                }
            }
            Some(syntax::OBJECT_LITERAL_EXPRESSION) => {
                for &child in &children {
                    let parts = probe.children(child);
                    let (Some(&name), Some(&last)) = (parts.first(), parts.last()) else {
                        continue;
                    };
                    let part = source.zip(probe.property_key(name)).and_then(|(ty, key)| {
                        interfaces::property(probe.snapshot, ty, &key).map(|property| property.ty)
                    });
                    match probe.kind_of(child) {
                        Some(syntax::PROPERTY_ASSIGNMENT) => self.pattern(last, part),
                        Some(syntax::SHORTHAND_PROPERTY_ASSIGNMENT) => self.pattern(name, part),
                        _ => self.pattern(last, None),
                    }
                }
            }
            _ => {
                let Some(place) = self.typed(target) else {
                    return;
                };
                self.waiting.push(match source {
                    Some(source) => Step::Compare(source, place),
                    None => Step::Trust(place),
                });
            }
        }
    }
}

/// Whether what is written in a `kind` is no operand of it: a statement, a
/// declaration, a clause or a type.
fn is_no_expression(kind: u16) -> bool {
    const FIRST_EXPRESSION: u16 = syntax::ARRAY_LITERAL_EXPRESSION;
    const FIRST_JSX: u16 = 284;
    const LAST_JSX: u16 = 296;
    syntax::is_type_node(kind)
        || kind < FIRST_EXPRESSION
        || (kind > syntax::TEMPLATE_SPAN && !(FIRST_JSX..=LAST_JSX).contains(&kind))
        // A function or a class, whose name this is.
        || matches!(kind, syntax::FUNCTION_EXPRESSION | syntax::CLASS_EXPRESSION)
}
