//! Which member of a union an object literal is written as.
//!
//! A union of object types is held erased, so its representation does not say
//! what a literal written for it is. The member does: `{ limit: 19 }` as an
//! `Optional`, whose `limit` may be missing, holds a tagged value where the
//! literal's own type holds a plain number, and every read of the slot is at
//! the member's layout. Built at its own type, the object went in as one shape
//! and came out as the other.
//!
//! So a literal is built as the member it is written as, wherever it is
//! written: a declaration's initializer, a returned value, an argument, a
//! property or an element of another literal, or either side of a choice.
//!
//! A member that states an index signature and no names is a table, and the
//! literal is built as one.

use super::{FuncBuilder, HirType, ManagedType, NodeId, TypeId, TypeKind, interfaces, syntax};
use crate::hir::instantiate::mentions_a_parameter;
use nts_semantic_schema::{DeclarationModifiers, LiteralValue, PropertyRecord, SignatureRecord};

/// How far out a literal's destination is looked for.
const DEPTH: u32 = 16;

impl FuncBuilder<'_> {
    /// The object member of the union `id`, an object literal, is written as.
    ///
    /// The member that declares every key the literal writes, and whose
    /// literal-typed properties admit what the literal gives them, as
    /// TypeScript tells a discriminated union's members apart. **Declares, not
    /// equals**: a literal may omit an optional property.
    ///
    /// One member or none. Where two fit, the literal is both, and choosing
    /// one would lay it out as only that one. Two tables held alike are one
    /// choice.
    pub(super) fn contextual_union_member(&self, id: NodeId) -> Option<TypeId> {
        let target = self.destinations(id, 0);
        if target.len() < 2 {
            return None;
        }
        self.member_written(id, &target)
    }

    fn member_written(&self, id: NodeId, target: &[TypeId]) -> Option<TypeId> {
        let fits = self.members_written(id, target);
        let (&first, rest) = fits.split_first()?;
        // A copy of a generic lays its own instance out, never the template
        // every copy shares.
        if mentions_a_parameter(self.snapshot, first) {
            return None;
        }
        (rest.is_empty()
            || self.held_as_a_table(first).is_some_and(|held| {
                rest.iter()
                    .all(|&other| self.held_as_a_table(other).as_ref() == Some(&held))
            }))
        .then_some(first)
    }

    /// The array the literal `id`, written for a union, is built as: the
    /// union's own array member, or several held alike.
    ///
    /// The literal's own type says what its elements are. `[{ b: 1 }]` for a
    /// `string | Json[]` is read as an array of `Json`, whose elements are held
    /// erased, and an array of pointers to `{ b: number }` is not one. A tuple
    /// of the literal's length is another member it could be, so it is left
    /// alone there.
    pub(super) fn contextual_union_array(&self, id: NodeId) -> Option<HirType> {
        let target = self.destinations(id, 0);
        if target.len() < 2 {
            return None;
        }
        let written = self.children(id).len();
        let mut found = None;
        for member in target {
            if let Some(TypeKind::Tuple(tuple)) =
                self.snapshot.types.get(member.0 as usize).map(|r| &r.kind)
            {
                if written > 0 && tuple.elements.len() == written {
                    return None;
                }
                continue;
            }
            let held = self.represent(member);
            if !matches!(held, Some(HirType::Managed(ManagedType::Array(_)))) {
                continue;
            }
            if mentions_a_parameter(self.snapshot, member) || found.is_some() && found != held {
                return None;
            }
            found = held;
        }
        found
    }

    /// Which of `candidates` the object literal `literal` can be: those that
    /// declare its keys, or, where none does, those that index them.
    fn members_written(&self, literal: NodeId, candidates: &[TypeId]) -> Vec<TypeId> {
        let written = self
            .children(literal)
            .into_iter()
            .map(|property| {
                let parts = self.children(property);
                let value = match self.kind_of(property) {
                    // Its keys are its source's.
                    Some(syntax::SPREAD_ASSIGNMENT) => return None,
                    Some(syntax::PROPERTY_ASSIGNMENT) => parts.last().copied(),
                    _ => None,
                };
                Some((self.literal_name(*parts.first()?)?, value))
            })
            .collect::<Option<Vec<_>>>();
        let Some(written) = written else {
            return Vec::new();
        };
        let properties = |ty: TypeId| match self
            .snapshot
            .types
            .get(ty.0 as usize)
            .map(|record| &record.kind)
        {
            Some(TypeKind::Object { properties }) => Some(properties),
            _ => None,
        };
        let named: Vec<TypeId> = candidates
            .iter()
            .copied()
            .filter(|&member| {
                properties(member).is_some_and(|properties| {
                    !properties.is_empty()
                        && written.iter().all(|(key, value)| {
                            properties
                                .iter()
                                .find(|property| property.name.is_name(key.as_ref()))
                                .is_some_and(|property| {
                                    value.is_none_or(|value| self.admits_literal(property, value))
                                })
                        })
                })
            })
            .collect();
        if !named.is_empty() || written.is_empty() {
            return named;
        }
        candidates
            .iter()
            .copied()
            .filter(|&member| {
                properties(member).is_some_and(Vec::is_empty)
                    && self.held_as_a_table(member).is_some()
                    && self.indexed(member).is_some_and(|value| {
                        !matches!(
                            self.snapshot.types.get(value.0 as usize).map(|r| &r.kind),
                            Some(TypeKind::Never)
                        )
                    })
            })
            .collect()
    }

    /// `ty`'s representation, where that is a table.
    pub(super) fn held_as_a_table(&self, ty: TypeId) -> Option<HirType> {
        self.represent(ty)
            .filter(|held| matches!(held, HirType::Managed(ManagedType::Table(..))))
    }

    /// What `ty` holds at a string it does not name.
    fn indexed(&self, ty: TypeId) -> Option<TypeId> {
        self.snapshot
            .index_signatures
            .get(&ty)?
            .iter()
            .find(|signature| {
                matches!(
                    self.snapshot
                        .types
                        .get(signature.key.0 as usize)
                        .map(|r| &r.kind),
                    Some(TypeKind::String)
                )
            })
            .map(|signature| signature.value)
    }

    /// Whether `property` can hold what `value` writes: not where its type is
    /// literals only and `value` is another literal.
    fn admits_literal(&self, property: &PropertyRecord, value: NodeId) -> bool {
        let value = self.through_parentheses(value);
        let is = |literal: &LiteralValue| match (self.kind_of(value), literal) {
            (
                Some(syntax::STRING_LITERAL | syntax::NO_SUBSTITUTION_TEMPLATE_LITERAL),
                LiteralValue::String(text),
            ) => self.node(value).text.as_ref() == Some(text),
            (Some(syntax::TRUE_KEYWORD), LiteralValue::Boolean(held)) => *held,
            (Some(syntax::FALSE_KEYWORD), LiteralValue::Boolean(held)) => !*held,
            (Some(syntax::NUMERIC_LITERAL), LiteralValue::Number(held)) => self
                .literal_name(value)
                .and_then(|text| text.parse::<f64>().ok())
                .is_none_or(|written| written.to_bits() == held.to_bits()),
            _ => false,
        };
        let stated = matches!(
            self.kind_of(value),
            Some(
                syntax::STRING_LITERAL
                    | syntax::NO_SUBSTITUTION_TEMPLATE_LITERAL
                    | syntax::TRUE_KEYWORD
                    | syntax::FALSE_KEYWORD
                    | syntax::NUMERIC_LITERAL
                    | syntax::NULL_KEYWORD
            )
        );
        if !stated {
            return true;
        }
        let kind = |ty: TypeId| self.snapshot.types.get(ty.0 as usize).map(|r| &r.kind);
        let only = [property.ty];
        let admitted = match kind(property.ty) {
            Some(TypeKind::Union(members)) => members.as_slice(),
            _ => &only,
        };
        admitted.iter().any(|&member| match kind(member) {
            Some(TypeKind::Literal(literal)) => is(literal),
            Some(TypeKind::Undefined | TypeKind::Void) => false,
            Some(TypeKind::Null) => self.kind_of(value) == Some(syntax::NULL_KEYWORD),
            _ => true,
        })
    }

    /// The types the position `id` is written in admits, as the checker states
    /// them, a union as its members. More than one is a literal's own
    /// ambiguity: each is a member some enclosing literal can be written as.
    ///
    /// A union held as one object -- `T | undefined`, an `IteratorResult`, whose
    /// object is the union's own -- is that object, so there is no choice.
    fn destinations(&self, id: NodeId, depth: u32) -> Vec<TypeId> {
        let mut members = Vec::new();
        for ty in self.destination_types(id, depth).unwrap_or_default() {
            match self.represent(ty) {
                Some(HirType::Managed(ManagedType::Object(held))) => {
                    if !members.contains(&held) {
                        members.push(held);
                    }
                }
                _ => self.flattened(ty, &mut members),
            }
        }
        members
    }

    fn flattened(&self, ty: TypeId, into: &mut Vec<TypeId>) {
        let ty = self.substitution.instance_of(ty).unwrap_or(ty);
        match self.snapshot.types.get(ty.0 as usize).map(|r| &r.kind) {
            Some(TypeKind::Union(members)) => {
                for &member in members {
                    self.flattened(member, into);
                }
            }
            _ if into.contains(&ty) => {}
            _ => into.push(ty),
        }
    }

    /// Whether `literal` can be a `ty`. An object literal is no function: a
    /// binding spells a callback interface as the closure C calls.
    fn could_be_written_as(&self, literal: NodeId, ty: TypeId) -> bool {
        if self.kind_of(literal) != Some(syntax::OBJECT_LITERAL_EXPRESSION) {
            return true;
        }
        let mut members = Vec::new();
        self.flattened(ty, &mut members);
        !self.members_written(literal, &members).is_empty()
    }

    /// The type `call` takes `argument` at.
    fn taken_by_the_call(&self, call: NodeId, argument: NodeId) -> Option<TypeId> {
        let site = self.invocation(call)?;
        // `Object`'s statics read what they are given at its own type:
        // `Object.entries` declares a table or an array-like, and walks the
        // properties the literal states.
        if self
            .builtin_global_member(site.callee)
            .is_some_and(|(global, _)| global.name == "Object")
        {
            return None;
        }
        let arguments = site.arguments(self);
        let at = arguments.iter().position(|&node| node == argument)?;
        // What a spread supplies has no length here.
        if arguments[..at]
            .iter()
            .any(|&before| self.kind_of(before) == Some(syntax::SPREAD_ELEMENT))
        {
            return None;
        }
        // The signature its arguments are converted to: a member a binding
        // spells takes the binding's, `CStrings` where lib.dom says
        // `BlobPart[]`.
        self.overriding_signature(call)
            .and_then(|signature| self.parameter_at(signature, at))
            .filter(|&ty| self.could_be_written_as(argument, ty))
            .or_else(|| {
                let target = self.snapshot.call_targets.get(&call)?.signature;
                self.parameter_at(self.snapshot.signatures.get(target.0 as usize)?, at)
            })
    }

    /// The type of the argument at `at`: an element's, for one a rest gathers.
    fn parameter_at(&self, signature: &SignatureRecord, at: usize) -> Option<TypeId> {
        let last = signature.parameters.len().checked_sub(1)?;
        let rest = &signature.parameters[last];
        if at < last || !rest.rest {
            return signature.parameters.get(at).map(|parameter| parameter.ty);
        }
        if let Some(positions) = self.fixed_arity_positions(rest.ty) {
            return positions.get(at - last).copied();
        }
        match self.snapshot.types.get(rest.ty.0 as usize)?.kind {
            TypeKind::Array(element) => Some(element),
            _ => None,
        }
    }

    fn destination_types(&self, id: NodeId, depth: u32) -> Option<Vec<TypeId>> {
        if depth > DEPTH {
            return None;
        }
        let parent = self.operand_parent(id)?;
        let typed = |node: NodeId| self.snapshot.node_types.get(&node).map(|&ty| vec![ty]);
        if self.invocation(parent).is_some() {
            return self.taken_by_the_call(parent, id).map(|ty| vec![ty]);
        }
        let onward = || self.destination_types(parent, depth + 1);
        match self.kind_of(parent)? {
            syntax::VARIABLE_DECLARATION | syntax::PROPERTY_DECLARATION | syntax::PARAMETER => self
                .children(parent)
                .into_iter()
                .find(|&node| self.kind_of(node).is_some_and(syntax::is_type_node))
                .and_then(typed),
            syntax::RETURN_STATEMENT => self
                .result_written(self.enclosing_callable(parent)?)
                .map(|ty| vec![ty]),
            syntax::ARROW_FUNCTION => self.result_written(parent).map(|ty| vec![ty]),
            syntax::BINARY_EXPRESSION => {
                let parts = self.children(parent);
                let [left, operator, right] = parts.as_slice() else {
                    return None;
                };
                match self.kind_of(*operator)? {
                    syntax::EQUALS_TOKEN if *right == id => typed(*left),
                    syntax::BAR_BAR_TOKEN | syntax::QUESTION_QUESTION_TOKEN => onward(),
                    syntax::AMPERSAND_AMPERSAND_TOKEN | syntax::COMMA_TOKEN if *right == id => {
                        onward()
                    }
                    _ => None,
                }
            }
            syntax::CONDITIONAL_EXPRESSION if self.children(parent).first() != Some(&id) => {
                onward()
            }
            syntax::PARENTHESIZED_EXPRESSION | syntax::SATISFIES_EXPRESSION => onward(),
            syntax::AS_EXPRESSION => typed(parent),
            syntax::PROPERTY_ASSIGNMENT => {
                let literal = self.syntactic_parent(parent)?;
                let outer = self.destinations(literal, depth + 1);
                // What the enclosing literal is built as decides its slots. One
                // that fits two members is built at its own type, and so is
                // what it holds.
                let owners = match outer.as_slice() {
                    [_] => outer,
                    _ => self.member_written(literal, &outer).into_iter().collect(),
                };
                let key = self.property_key(*self.children(parent).first()?)?;
                Some(
                    owners
                        .into_iter()
                        .filter_map(|owner| {
                            interfaces::property(self.snapshot, owner, &key)
                                .map(|property| property.ty)
                                .or_else(|| self.indexed(owner))
                        })
                        .collect(),
                )
            }
            syntax::ARRAY_LITERAL_EXPRESSION => {
                let at = self
                    .children(parent)
                    .iter()
                    .position(|child| *child == id)?;
                let elements = self
                    .destinations(parent, depth + 1)
                    .into_iter()
                    .filter_map(|ty| match &self.snapshot.types.get(ty.0 as usize)?.kind {
                        TypeKind::Array(element) => Some(*element),
                        TypeKind::Tuple(tuple) => tuple.elements.get(at).copied(),
                        _ => None,
                    });
                Some(elements.collect())
            }
            _ => None,
        }
    }

    /// What `callable` returns, or fulfils its promise with. A generator's
    /// `return` answers its iterator and is left alone.
    fn result_written(&self, callable: NodeId) -> Option<TypeId> {
        let modifiers = self.node(callable).modifiers;
        if modifiers.contains(DeclarationModifiers::GENERATOR) {
            return None;
        }
        let returned = self.declared_result_type(callable)?;
        if !modifiers.contains(DeclarationModifiers::ASYNC) {
            return Some(returned);
        }
        self.snapshot
            .type_arguments
            .get(&returned)?
            .first()
            .copied()
    }
}
