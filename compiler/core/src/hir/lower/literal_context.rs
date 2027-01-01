//! The storage layout a literal is written into.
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

use super::{
    Diagnostic, FuncBuilder, HirType, Layout, ManagedType, MemberKind, NodeId, PropertyKey, TypeId,
    TypeKind, elision_patterns, interfaces, syntax,
};
use crate::hir::instantiate::mentions_a_parameter;
use nts_semantic_schema::{DeclarationModifiers, LiteralValue, PropertyRecord, SignatureRecord};

/// How far out a literal's destination is looked for.
const DEPTH: u32 = 16;

/// Whether a value of the type is a primitive, which no object type holds.
const fn is_primitive(kind: &TypeKind) -> bool {
    matches!(
        kind,
        TypeKind::Void
            | TypeKind::Undefined
            | TypeKind::Null
            | TypeKind::Boolean
            | TypeKind::Number
            | TypeKind::BigInt
            | TypeKind::String
            | TypeKind::Symbol
            | TypeKind::UniqueSymbol
            | TypeKind::Literal(_)
    )
}

impl<'s> FuncBuilder<'s> {
    /// The object member of the union `id`, an object literal, is written as.
    ///
    /// The member that declares every key the literal writes, whose required
    /// keys it writes, and whose properties hold what it gives them, by the
    /// checker's types: TypeScript tells the members apart the same way.
    ///
    /// A literal several members can be is every one of them, and is read as
    /// each. It is built as one whose object the others read right
    /// ([`Self::reads_alike`]). `None` where there is none, which
    /// [`Self::check_the_other_members`] refuses.
    pub(super) fn contextual_union_member(&self, id: NodeId) -> Option<TypeId> {
        let target = self.destinations(id, 0);
        if target.len() < 2 {
            return None;
        }
        self.member_written(id, &target)
    }

    /// What the literal `id` is wanted as, where only one type is: the type the
    /// whole expression it is a part of goes to, past every choice, comma and
    /// grouping that hands its value on.
    ///
    /// `n ? { show() {} } : new T()` returned as a `Shown` is a union of the
    /// literal's own type and `T`, which says nothing about `Shown`. The slot
    /// does, and it is read off the syntax: the collector of a literal's methods
    /// asks before anything is lowered, and has to name the type the object is
    /// then built as.
    pub(super) fn contextual_destination(&self, id: NodeId) -> Option<HirType> {
        let mut wanted = self.destinations(id, 0);
        // An absence beside it is no other object to be.
        wanted.retain(|ty| !self.holds_only_absences(*ty));
        let [only] = wanted.as_slice() else {
            return None;
        };
        // One extending a type nts has no layout for cannot be built.
        self.represent(*only).filter(|ty| {
            !matches!(ty, HirType::Managed(ManagedType::Object(object))
                if self.representable_bases(id, *object).is_err())
        })
    }

    /// Whether `id` is a value a conditional, a logical operator or a comma may
    /// hand on.
    pub(super) fn is_an_arm(&self, id: NodeId) -> bool {
        let Some(parent) = self.operand_parent(id) else {
            return false;
        };
        match self.kind_of(parent) {
            Some(syntax::CONDITIONAL_EXPRESSION) => true,
            Some(syntax::PARENTHESIZED_EXPRESSION | syntax::SATISFIES_EXPRESSION) => {
                self.is_an_arm(parent)
            }
            Some(syntax::BINARY_EXPRESSION) => {
                matches!(self.children(parent)[..], [_, operator, _]
                if matches!(self.kind_of(operator), Some(
                    syntax::BAR_BAR_TOKEN
                        | syntax::AMPERSAND_AMPERSAND_TOKEN
                        | syntax::QUESTION_QUESTION_TOKEN
                        | syntax::COMMA_TOKEN
                )))
            }
            _ => false,
        }
    }

    fn member_written(&self, id: NodeId, target: &[TypeId]) -> Option<TypeId> {
        let fits = self.members_written(id, target);
        let first = *fits.first()?;
        // A copy of a generic lays its own instance out, never the template
        // every copy shares.
        if fits
            .iter()
            .any(|&member| mentions_a_parameter(self.snapshot, member))
        {
            return None;
        }
        if let Some(held) = self.held_as_a_table(first) {
            return fits
                .iter()
                .all(|&other| self.held_as_a_table(other).as_ref() == Some(&held))
                .then_some(first);
        }
        fits.iter().copied().find(|&member| {
            fits.iter()
                .all(|&other| other == member || self.reads_alike(id, member, other))
        })
    }

    /// Whether an object the literal `id` builds as `member` can be read as
    /// `other`, as far as the two types' properties say: what the literal
    /// writes is where `other` looks for it, and what it does not write reads
    /// as absent.
    pub(super) fn reads_alike(&self, id: NodeId, member: TypeId, other: TypeId) -> bool {
        let slots = |ty: TypeId| -> Vec<(&PropertyRecord, Option<HirType>)> {
            self.properties(ty)
                .iter()
                .filter(|property| property.kind.is_stored())
                .map(|property| {
                    let held = if property.optional {
                        Some(HirType::Erased)
                    } else {
                        self.represent(property.ty)
                    };
                    (property, held)
                })
                .collect()
        };
        let written = self.written_by(id).unwrap_or_default();
        let writes = |property: &PropertyRecord| {
            written
                .iter()
                .any(|(key, _)| property.name.is_name(key.as_ref()))
        };
        let (built, read) = (slots(member), slots(other));
        built.len() >= read.len()
            && built
                .iter()
                .zip(&read)
                .all(|((have, held), (want, wanted))| {
                    if writes(want) {
                        have.name == want.name && held == wanted
                    } else {
                        !writes(have)
                            && *held == Some(HirType::Erased)
                            && *wanted == Some(HirType::Erased)
                    }
                })
    }

    /// Refuse the object literal `id`, about to be built as `built`, where
    /// another member of the union it is written for reads the object
    /// otherwise than it is: at the layouts themselves, which
    /// [`Self::reads_alike`] could only expect.
    pub(super) fn check_the_other_members(
        &mut self,
        id: NodeId,
        built: TypeId,
    ) -> Result<(), Diagnostic> {
        let target = self.destinations(id, 0);
        if target.len() < 2 {
            return Ok(());
        }
        let fits = self.members_written(id, &target);
        if fits.len() < 2
            || fits.iter().any(|&member| {
                self.held_as_a_table(member).is_some()
                    || mentions_a_parameter(self.snapshot, member)
                    || !matches!(
                        self.represent(member),
                        Some(HirType::Managed(ManagedType::Object(_)))
                    )
            })
        {
            return Ok(());
        }
        let written = self.written_by(id).unwrap_or_default();
        let layout = self.layout_of(id, built)?;
        for other in fits {
            let read = self.layout_of(id, other)?;
            let bit = |layout: &Layout, key: &PropertyKey| {
                crate::hir::presence::of(layout, |name| self.keeps_presence(name), key)
            };
            let alike = read.fields.iter().enumerate().all(|(at, want)| {
                let Some(have) = layout.fields.get(at) else {
                    return false;
                };
                let writes =
                    |name: &PropertyKey| written.iter().any(|(key, _)| name.is_name(key.as_ref()));
                if writes(&want.name) {
                    have.name == want.name
                        && have.ty == want.ty
                        && bit(&layout, &want.name) == bit(&read, &want.name)
                } else {
                    !writes(&have.name) && have.ty == HirType::Erased && want.ty == HirType::Erased
                }
            });
            if !alike {
                return Err(self.unsupported(
                    id,
                    "an object literal that two members of its union can be, which lay out what \
                     it writes differently, so one object cannot be read as both",
                ));
            }
        }
        Ok(())
    }

    /// The layout of a literal written for an array, tuple or union.
    ///
    /// The literal's own type says what its elements are. `[{ b: 1 }]` for a
    /// `string | Json[]` is read as an array of `Json`, whose elements are held
    /// erased, and an array of pointers to `{ b: number }` is not one. A tuple
    /// of the literal's length is another member it could be, so it is left
    /// alone there. One array is asked for too: a tuple of unlike positions
    /// holds each erased, and says nothing of `[1, 2]` written for its
    /// `(number | string)[]`.
    pub(super) fn contextual_array_literal(
        &mut self,
        id: NodeId,
    ) -> Result<Option<HirType>, Diagnostic> {
        let target = self.destinations(id, 0);
        if let [member] = target.as_slice() {
            // A literal in a tagged recursive slot still builds the array
            // its destination describes, including empty child literals.
            if super::representations::recursive_array(self.snapshot, *member) {
                return Ok(self.represent(*member));
            }
            if matches!(
                self.snapshot.types.get(member.0 as usize).map(|r| &r.kind),
                Some(TypeKind::Tuple(_))
            ) {
                return self.contextual_tuple_literal(id, *member);
            }
        }
        let written = self.children(id).len();
        let mut found = None;
        for member in target {
            if let Some(TypeKind::Tuple(tuple)) =
                self.snapshot.types.get(member.0 as usize).map(|r| &r.kind)
            {
                if written > 0 && tuple.elements.len() == written {
                    return Ok(None);
                }
                continue;
            }
            let held = self.represent(member);
            if !matches!(held, Some(HirType::Managed(ManagedType::Array(_)))) {
                continue;
            }
            if mentions_a_parameter(self.snapshot, member) || found.is_some() && found != held {
                return Ok(None);
            }
            found = held;
        }
        Ok(found)
    }

    /// The array view a recursive union will read from its tagged slot.
    /// Keep a typed array's identity when it enters that slot. Its existing
    /// aliases and the recursive read must agree on one element layout.
    pub(super) fn recursive_array_erasure_view(
        &self,
        source: NodeId,
        held: &HirType,
    ) -> Result<Option<HirType>, Diagnostic> {
        let HirType::Managed(ManagedType::Array(element)) = held else {
            return Ok(None);
        };
        if **element == HirType::Erased {
            return Ok(None);
        }
        let source = if self.kind_of(source) == Some(syntax::BINARY_EXPRESSION) {
            self.children(source)
                .first()
                .and_then(|&target| self.assigned_value(target))
                .unwrap_or(source)
        } else {
            source
        };
        let Some(given) = self.read_type(source) else {
            return Ok(None);
        };
        let view = HirType::Managed(ManagedType::Array(Box::new(HirType::Erased)));
        let mut recursive = false;
        let mut differs = false;
        for member in self.destinations(source, 0) {
            if !self.can_hold(member, given, 0) {
                continue;
            }
            if let Some(held @ HirType::Managed(ManagedType::Array(_))) = self.represent(member) {
                differs |= held != view;
                recursive |= super::representations::array_slot_is_tagged(self.snapshot, member);
            }
        }
        if recursive && differs {
            return Err(self.unsupported(
                source,
                "an array that can enter two members of a recursive union with different element layouts",
            ));
        }
        Ok(recursive.then_some(view))
    }

    /// An array of values of any type, where `any` or `unknown` is what the
    /// array literal `id` is written for.
    ///
    /// Asked of the checker's type: a union no single layout holds is erased
    /// too, and `string[] | number[]` does not take an array of anything.
    pub(super) fn array_of_anything(&self, id: NodeId) -> Option<HirType> {
        let destinations = self.destinations(id, 0);
        let [slot] = destinations.as_slice() else {
            return None;
        };
        matches!(
            self.snapshot.types.get(slot.0 as usize).map(|r| &r.kind),
            Some(TypeKind::Any | TypeKind::Unknown)
        )
        .then(|| HirType::Managed(ManagedType::Array(Box::new(HirType::Erased))))
    }

    fn contextual_tuple_literal(
        &mut self,
        literal: NodeId,
        target: TypeId,
    ) -> Result<Option<HirType>, Diagnostic> {
        let Some((positions, elements)) = self.contextual_tuple_positions(literal, target) else {
            return Ok(None);
        };
        // A destination can hold its positions at one element type even
        // when the literal's own types would require separate fields.
        let layout = self.represent(target);
        if matches!(&layout, Some(HirType::Managed(ManagedType::Array(element))) if **element == HirType::Erased)
        {
            for (element, &wanted) in elements.into_iter().zip(positions) {
                self.check_tuple_reference(element, wanted)?;
            }
        }
        Ok(layout)
    }

    fn contextual_tuple_positions(
        &self,
        literal: NodeId,
        target: TypeId,
    ) -> Option<(&'s [TypeId], Vec<NodeId>)> {
        let TypeKind::Tuple(tuple) = &self.snapshot.types.get(target.0 as usize)?.kind else {
            return None;
        };
        let elements = self.children(literal);
        (tuple.elements.len() == elements.len()).then_some((&tuple.elements, elements))
    }

    /// What a contextual tuple position names even when the tuple stores
    /// every element erased. The object literal must be built as that record
    /// before it goes into the erased slot.
    pub(super) fn contextual_tuple_element(&self, id: NodeId) -> Option<HirType> {
        let tuple = self.operand_parent(id)?;
        if self.kind_of(tuple) != Some(syntax::ARRAY_LITERAL_EXPRESSION) {
            return None;
        }
        let destination = self.destinations(tuple, 0);
        let [target] = destination.as_slice() else {
            return None;
        };
        let (positions, elements) = self.contextual_tuple_positions(tuple, *target)?;
        let index = elements.iter().position(|&element| element == id)?;
        self.represent(*positions.get(index)?)
    }

    /// An erased slot does not change the class of an object. A narrowed
    /// reference can still carry a structural owner that entered through a
    /// union, without the layout conversion a typed slot would have asked for.
    /// #1878 and #1879 remove this refusal once those reads can use the owner's layout.
    fn check_tuple_reference(&mut self, element: NodeId, wanted: TypeId) -> Result<(), Diagnostic> {
        let is_literal = self.kind_of(element) == Some(syntax::OBJECT_LITERAL_EXPRESSION);
        let literal_owner = is_literal
            .then(|| self.literal_member_owner(element))
            .flatten();
        let Some(written) =
            literal_owner.or_else(|| self.snapshot.node_types.get(&element).copied())
        else {
            return Ok(());
        };
        let mut sources = Vec::new();
        self.flattened(written, &mut sources);
        let mut destinations = Vec::new();
        self.flattened(wanted, &mut destinations);
        for source in sources {
            let Some(HirType::Managed(ManagedType::Object(held))) = self.represent(source) else {
                continue;
            };
            let targets = self.tuple_reference_targets(source, &destinations);
            if targets.is_empty() {
                continue;
            }
            let owners = if is_literal {
                Vec::new()
            } else {
                self.hierarchy.access_families.structural_owners(self, held)
            };
            for owner in std::iter::once(held).chain(owners) {
                if targets
                    .iter()
                    .any(|&target| self.tuple_reference_fits(element, owner, target))
                {
                    continue;
                }
                return Err(self.unsupported(
                    element,
                    &format!(
                        "a tuple element carrying {} whose object layout does not match {}",
                        self.type_in_a_message(owner),
                        self.type_in_a_message(targets[0]),
                    ),
                ));
            }
        }
        Ok(())
    }

    fn tuple_reference_targets(&self, source: TypeId, destinations: &[TypeId]) -> Vec<TypeId> {
        destinations
            .iter()
            .filter(|&&wanted| self.can_hold(wanted, source, 0))
            .map(|&wanted| match self.represent(wanted) {
                Some(HirType::Managed(ManagedType::Object(target))) => Some(target),
                _ => None,
            })
            .collect::<Option<_>>()
            .unwrap_or_default()
    }

    fn tuple_reference_fits(&mut self, element: NodeId, owner: TypeId, target: TypeId) -> bool {
        owner == target
            || self.extends(owner, target)
            || self.not_a_prefix(element, owner, target).is_none()
    }

    /// Which of `candidates` the object literal `literal` can be: those that
    /// declare its keys and hold its values, or, where none does, those that
    /// index them.
    ///
    /// Where the keys fit and no one member holds every value, the literal is
    /// one of several and which is only known when it runs: `{ kind }`, with
    /// `kind` an `"a" | "b"`. All of them, then.
    fn members_written(&self, literal: NodeId, candidates: &[TypeId]) -> Vec<TypeId> {
        let Some(written) = self.written_by(literal) else {
            return Vec::new();
        };
        let mut named: Vec<TypeId> = candidates
            .iter()
            .copied()
            .filter(|&member| self.declares_what_is_written(member, &written))
            .collect();
        let holding: Vec<TypeId> = named
            .iter()
            .copied()
            .filter(|&member| self.holds_what_is_written(literal, member, &written, 0))
            .collect();
        if !holding.is_empty() {
            named = holding;
        }
        if !named.is_empty() || written.is_empty() {
            return named;
        }
        candidates
            .iter()
            .copied()
            .filter(|&member| {
                self.properties(member).is_empty()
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

    pub(super) fn properties(&self, ty: TypeId) -> &[PropertyRecord] {
        match self.snapshot.types.get(ty.0 as usize).map(|r| &r.kind) {
            Some(TypeKind::Object { properties }) => properties,
            _ => &[],
        }
    }

    /// The keys the object literal `literal` writes, each with the expression
    /// that gives its value where one is written beside it. `None` where a key
    /// is not known here.
    fn written_by(&self, literal: NodeId) -> Option<Vec<(String, Option<NodeId>)>> {
        let mut written = Vec::new();
        for property in self.children(literal) {
            let parts = self.children(property);
            let value = match self.kind_of(property) {
                // Its keys are its source's: the literal's own type has them.
                Some(syntax::SPREAD_ASSIGNMENT) => return None,
                Some(syntax::PROPERTY_ASSIGNMENT) => parts.last().copied(),
                _ => None,
            };
            written.push((self.literal_name(*parts.first()?)?, value));
        }
        Some(written)
    }

    /// Whether `member` declares every key of `written`, and `written` has
    /// every key it requires.
    fn declares_what_is_written(
        &self,
        member: TypeId,
        written: &[(String, Option<NodeId>)],
    ) -> bool {
        let properties = self.properties(member);
        !properties.is_empty()
            && written.iter().all(|(key, _)| {
                properties
                    .iter()
                    .any(|property| property.name.is_name(key.as_ref()))
            })
            && properties.iter().all(|property| {
                property.optional
                    || self.admits_undefined(Some(property.ty))
                    || written
                        .iter()
                        .any(|(key, _)| property.name.is_name(key.as_ref()))
            })
    }

    /// Whether each property of `member` can hold what `literal` gives it.
    fn holds_what_is_written(
        &self,
        literal: NodeId,
        member: TypeId,
        written: &[(String, Option<NodeId>)],
        depth: u32,
    ) -> bool {
        let own = self
            .snapshot
            .node_types
            .get(&literal)
            .map_or(&[][..], |&ty| self.properties(ty));
        written.iter().all(|(key, value)| {
            let Some(property) = self
                .properties(member)
                .iter()
                .find(|property| property.name.is_name(key.as_ref()))
            else {
                return false;
            };
            if let Some(value) = value.map(|value| self.through_parentheses(value))
                && self.kind_of(value) == Some(syntax::OBJECT_LITERAL_EXPRESSION)
            {
                return self.literal_can_be(value, property.ty, depth + 1);
            }
            // The expression's type is the narrowed one, and the literal's own
            // property has it where the key is its own value (`{ kind }`).
            let mut given = value
                .and_then(|value| self.snapshot.node_types.get(&value).copied())
                .into_iter()
                .chain(
                    own.iter()
                        .find(|written| written.name.is_name(key.as_ref()))
                        .map(|written| written.ty),
                )
                .peekable();
            given.peek().is_none() || given.any(|ty| self.can_hold(property.ty, ty, depth + 1))
        })
    }

    /// Whether the object literal `literal` can be a `ty`: a nested literal's
    /// keys count, since one its slot's type does not declare has no storage.
    fn literal_can_be(&self, literal: NodeId, ty: TypeId, depth: u32) -> bool {
        let mut members = Vec::new();
        self.flattened(ty, &mut members);
        let Some(written) = self.written_by(literal) else {
            return true;
        };
        depth > DEPTH
            || members.iter().any(|&member| {
                match self.snapshot.types.get(member.0 as usize).map(|r| &r.kind) {
                    Some(TypeKind::Object { properties }) if !properties.is_empty() => {
                        self.declares_what_is_written(member, &written)
                            && self.holds_what_is_written(literal, member, &written, depth)
                    }
                    Some(kind) => !is_primitive(kind),
                    None => true,
                }
            })
    }

    /// Whether a `to` can hold a `from`, as TypeScript's assignability tells
    /// members of a union apart. `true` where the kinds do not decide it.
    fn can_hold(&self, to: TypeId, from: TypeId, depth: u32) -> bool {
        if to == from || depth > DEPTH {
            return true;
        }
        let kind = |ty: TypeId| self.snapshot.types.get(ty.0 as usize).map(|r| &r.kind);
        let (Some(wanted), Some(given)) = (kind(to), kind(from)) else {
            return true;
        };
        if let Some(held) = self.contents_can_be_held(to, from, depth) {
            return held;
        }
        match (wanted, given) {
            (TypeKind::Any | TypeKind::Unknown | TypeKind::Evolving, _)
            | (_, TypeKind::Any | TypeKind::Evolving | TypeKind::Never)
            | (TypeKind::Undefined | TypeKind::Void, TypeKind::Undefined | TypeKind::Void) => true,
            (TypeKind::Never, _) => false,
            (_, TypeKind::Union(members)) => members
                .iter()
                .all(|&from| self.can_hold(to, from, depth + 1)),
            // `boolean` is `true | false`, whichever way it is recorded.
            (TypeKind::Union(members), TypeKind::Boolean) => {
                let states = |state: bool| {
                    members.iter().any(|&member| {
                        kind(member) == Some(&TypeKind::Literal(LiteralValue::Boolean(state)))
                    })
                };
                states(true) && states(false)
                    || members.iter().any(|&to| self.can_hold(to, from, depth + 1))
            }
            (TypeKind::Union(members), _) => {
                members.iter().any(|&to| self.can_hold(to, from, depth + 1))
            }
            (TypeKind::Literal(wanted), TypeKind::Literal(given)) => wanted == given,
            (wanted, TypeKind::Literal(given)) if is_primitive(wanted) => {
                *wanted
                    == match given {
                        LiteralValue::Boolean(_) => TypeKind::Boolean,
                        LiteralValue::Number(_) => TypeKind::Number,
                        LiteralValue::String(_) => TypeKind::String,
                        LiteralValue::BigInt(_) => TypeKind::BigInt,
                    }
            }
            (wanted, given) if is_primitive(wanted) && is_primitive(given) => wanted == given,
            (TypeKind::Object { properties: wanted }, TypeKind::Object { properties: given }) => {
                wanted.iter().all(
                    |want| match given.iter().find(|have| have.name == want.name) {
                        Some(have) => {
                            (want.optional || !have.optional)
                                && self.can_hold(want.ty, have.ty, depth + 1)
                        }
                        None => want.optional || want.kind != MemberKind::Field,
                    },
                )
            }
            (TypeKind::Array(wanted), TypeKind::Array(given)) => {
                self.can_hold(*wanted, *given, depth + 1)
            }
            (TypeKind::Array(wanted), TypeKind::Tuple(given)) => given
                .elements
                .iter()
                .all(|&from| self.can_hold(*wanted, from, depth + 1)),
            // `[]` holds no element.
            (TypeKind::Tuple(wanted), TypeKind::Array(given)) => {
                !wanted.elements.is_empty() || kind(*given) == Some(&TypeKind::Never)
            }
            (TypeKind::Tuple(wanted), TypeKind::Tuple(given)) => {
                !wanted.elements.is_empty() || given.elements.is_empty()
            }
            // `{}` holds every value but the absences.
            (TypeKind::Object { properties }, given) if is_primitive(given) => {
                properties.is_empty()
                    && !matches!(given, TypeKind::Undefined | TypeKind::Void | TypeKind::Null)
            }
            (wanted, given) => {
                !(is_primitive(wanted) || is_primitive(given))
                    || matches!(
                        (wanted, given),
                        (
                            TypeKind::TemplateLiteral { .. },
                            TypeKind::String | TypeKind::Literal(_)
                        ) | (TypeKind::String, TypeKind::TemplateLiteral { .. })
                            | (TypeKind::Symbol, TypeKind::UniqueSymbol)
                            | (
                                TypeKind::TypeParameter { .. }
                                    | TypeKind::Conditional { .. }
                                    | TypeKind::IndexedAccess { .. }
                                    | TypeKind::KeyOf(_)
                                    | TypeKind::Intersection(_)
                                    | TypeKind::Structured,
                                _
                            )
                            | (
                                _,
                                TypeKind::TypeParameter { .. }
                                    | TypeKind::Conditional { .. }
                                    | TypeKind::IndexedAccess { .. }
                                    | TypeKind::KeyOf(_)
                                    | TypeKind::Intersection(_)
                                    | TypeKind::Structured
                            )
                    )
            }
        }
    }

    /// Whether a `Map`, `Set` or promise `to` can hold what a `from` of the same
    /// kind does; `None` where they are no two of one kind. Their members are
    /// methods, which do not tell `Map<string, number>` from `Map<string, Node>`.
    fn contents_can_be_held(&self, to: TypeId, from: TypeId, depth: u32) -> Option<bool> {
        let arguments = |ty: TypeId| self.snapshot.type_arguments.get(&ty);
        let (wanted, given) = (arguments(to)?, arguments(from)?);
        let alike = matches!(
            (self.represent(to)?, self.represent(from)?),
            (
                HirType::Managed(ManagedType::Map(..)),
                HirType::Managed(ManagedType::Map(..))
            ) | (
                HirType::Managed(ManagedType::Set(_)),
                HirType::Managed(ManagedType::Set(_))
            ) | (
                HirType::Managed(ManagedType::Promise(_)),
                HirType::Managed(ManagedType::Promise(_))
            )
        );
        (alike && wanted.len() == given.len()).then(|| {
            wanted
                .iter()
                .zip(given)
                .all(|(&to, &from)| self.can_hold(to, from, depth + 1))
        })
    }

    /// `ty`'s representation, where that is a table.
    pub(super) fn held_as_a_table(&self, ty: TypeId) -> Option<HirType> {
        self.represent(ty)
            .filter(|held| matches!(held, HirType::Managed(ManagedType::Table(..))))
    }

    /// What `ty` holds at a string it does not name.
    pub(super) fn indexed(&self, ty: TypeId) -> Option<TypeId> {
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

    /// The types the position `id` is written in admits, as the checker states
    /// them, a union as its members. More than one is a literal's own
    /// ambiguity: each is a member some enclosing literal can be written as.
    ///
    /// A union held as one object -- `T | undefined`, an `IteratorResult`, whose
    /// object is the union's own -- is that object, so there is no choice.
    pub(super) fn destinations(&self, id: NodeId, depth: u32) -> Vec<TypeId> {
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
    pub(super) fn taken_by_the_call(&self, call: NodeId, argument: NodeId) -> Option<TypeId> {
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
        // An elision pattern that accepts any iterable takes the argument
        // erased. Its synthetic tuple describes the pattern's reads.
        if self
            .declared_parameter(call, at)
            .is_some_and(|(parameter, _)| elision_patterns::takes_any_iterable(self, parameter))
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

    /// Whether all written destination types of this expression carry undefined.
    pub(super) fn destination_admits_undefined(&self, id: NodeId) -> bool {
        self.destination_types(id, 0).is_some_and(|types| {
            !types.is_empty() && types.iter().all(|ty| self.admits_undefined(Some(*ty)))
        })
    }

    /// Whether every type a value at `id` is put at admits `null` where
    /// `null` is asked and `undefined` where `undefined` is, or is held with
    /// its tag, which says any of them.
    pub(super) fn destination_admits(&self, id: NodeId, (null, undefined): (bool, bool)) -> bool {
        self.destination_types(id, 0).is_some_and(|types| {
            !types.is_empty()
                && types.iter().all(|ty| {
                    let parts = self.parts_of(*ty);
                    self.represent(*ty) == Some(HirType::Erased)
                        || (parts.null || !null) && (parts.undefined || !undefined)
                })
        })
    }

    pub(super) fn destination_types(&self, id: NodeId, depth: u32) -> Option<Vec<TypeId>> {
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
            syntax::YIELD_EXPRESSION if self.yielded_value(parent) == Some(id) => self
                .yield_written(self.enclosing_callable(parent)?)
                .map(|ty| vec![ty]),
            syntax::BINARY_EXPRESSION => {
                let parts = self.children(parent);
                let [left, operator, right] = parts.as_slice() else {
                    return None;
                };
                let operator = self.kind_of(*operator)?;
                match operator {
                    syntax::EQUALS_TOKEN
                    | syntax::AMPERSAND_AMPERSAND_EQUALS_TOKEN
                    | syntax::BAR_BAR_EQUALS_TOKEN
                    | syntax::QUESTION_QUESTION_EQUALS_TOKEN
                        if *right == id =>
                    {
                        // A destructuring pattern reads values from the
                        // source. It has no slot for the source itself.
                        if matches!(
                            self.kind_of(*left),
                            Some(
                                syntax::ARRAY_LITERAL_EXPRESSION
                                    | syntax::OBJECT_LITERAL_EXPRESSION
                            )
                        ) {
                            return None;
                        }
                        typed(*left)
                    }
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
            syntax::PARENTHESIZED_EXPRESSION
            | syntax::SATISFIES_EXPRESSION
            | syntax::NON_NULL_EXPRESSION => onward(),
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

    /// The value `yield value` hands over. `yield*` hands over another
    /// iterable's.
    pub(super) fn yielded_value(&self, id: NodeId) -> Option<NodeId> {
        match self.children(id).as_slice() {
            [value] if self.kind_of(*value) != Some(syntax::ASTERISK_TOKEN) => Some(*value),
            _ => None,
        }
    }

    /// What the generator `callable` hands over: the first argument of the
    /// `Generator`, `Iterable` or `Iterator` it is declared to return.
    pub(super) fn yield_written(&self, callable: NodeId) -> Option<TypeId> {
        self.snapshot
            .type_arguments
            .get(&self.declared_result_type(callable)?)?
            .first()
            .copied()
    }

    /// What `callable` returns, or fulfils its promise with. A generator's
    /// `return` answers its iterator and is left alone.
    pub(super) fn result_written(&self, callable: NodeId) -> Option<TypeId> {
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
