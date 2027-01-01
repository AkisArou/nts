//! What `{ ...error }` holds.
//!
//! The checker types a copy of an error with every property of the error's type,
//! `message` and `name` among them. JavaScript copies an object's own
//! enumerable properties, which an error's `message` never is and its `name`
//! only where a constructor assigned one ([`super::error_keys`]). So the types
//! of such copies are corrected before anything reads them: the properties the
//! copy has not are taken out, and the rest are put in the order the literal
//! gives them. Every reader of the type then sees the object that is built.
//!
//! A read of a property taken out is refused by name
//! ([`FuncBuilder::missing_from_a_copy`]): it is `undefined`, where the
//! checker says a string.

use std::collections::BTreeMap;

use nts_semantic_schema::{PropertyRecord, SemanticSnapshot};
use rustc_hash::{FxHashMap, FxHashSet};

use super::{
    Declares, Diagnostic, FuncBuilder, LoweringSnapshot, NodeId, PropertyKey, SymbolId, TypeId,
    TypeKind,
    error_keys::{an_error_has, made_by_new},
    property_presence::added_keys,
    provided, syntax,
};

/// The snapshot with the types of the program's copies of errors corrected, and
/// which types those are; `None` for a program with none to correct.
pub(super) fn corrected(
    snapshot: &SemanticSnapshot,
) -> Option<(SemanticSnapshot, FxHashSet<TypeId>)> {
    let (copies, bindings) = possible_copies(snapshot);
    if copies.is_empty() && bindings.is_empty() {
        return None;
    }
    let indexed = LoweringSnapshot::new(snapshot);
    let mut probe = FuncBuilder::probe(&indexed);
    let added = added_keys(&indexed, &probe);
    probe.added_keys = std::rc::Rc::new(added);
    let records = Records::new(snapshot);
    let mut written: BTreeMap<TypeId, Vec<String>> = BTreeMap::new();
    let mut remember = |target, keys: Vec<String>| {
        let Some(made) = records.made_by(target) else {
            return;
        };
        // Two copies may be typed alike and copy errors of two classes.
        written
            .entry(made)
            .and_modify(|all| all.retain(|key| keys.contains(key)))
            .or_insert(keys);
    };
    for literal in copies {
        remember(literal, probe.written_by_a_copy(literal));
    }
    for binding in bindings {
        if let Some(rest) = probe.object_rest_site(binding)
            && let Some(source) = rest
                .source_type
                .filter(|&ty| is_an_error_type(snapshot, ty))
            && let Some(excluded) = rest.excluded
        {
            let mut keys = probe.the_error_gives(rest.source.unwrap_or(rest.target), source);
            keys.retain(|key| !excluded.iter().any(|excluded| excluded.is_name(key)));
            remember(rest.target, keys);
        }
    }
    if written.is_empty() {
        return None;
    }
    let types: Vec<(TypeId, &Vec<String>)> = written
        .iter()
        .flat_map(|(made, keys)| records.alike(*made).map(move |ty| (ty, keys)))
        .collect();
    let mut corrected = snapshot.clone();
    for (ty, written) in &types {
        if let TypeKind::Object { properties } = &mut corrected.types[ty.0 as usize].kind {
            hold_what_is_written(properties, written);
        }
    }
    Some((corrected, types.into_iter().map(|(ty, _)| ty).collect()))
}

fn possible_copies(snapshot: &SemanticSnapshot) -> (Vec<NodeId>, Vec<NodeId>) {
    use super::snapshot_queries::{direct_children, kind_at};
    let mut literals = Vec::new();
    let mut bindings = Vec::new();
    for id in (0..snapshot.nodes.len()).filter_map(|at| u32::try_from(at).ok().map(NodeId)) {
        match kind_at(snapshot, id) {
            Some(syntax::OBJECT_LITERAL_EXPRESSION)
                if errors_spread_in(snapshot, id).next().is_some() =>
            {
                literals.push(id);
            }
            Some(syntax::BINDING_ELEMENT)
                if nts_semantic_schema::walk::parent(snapshot, id).is_some_and(|parent| {
                    kind_at(snapshot, parent) == Some(syntax::OBJECT_BINDING_PATTERN)
                }) && direct_children(snapshot, id)
                    .iter()
                    .any(|&child| kind_at(snapshot, child) == Some(syntax::DOT_DOT_DOT_TOKEN)) =>
            {
                bindings.push(id);
            }
            _ => {}
        }
    }
    (literals, bindings)
}

/// The types of the errors `literal` spreads.
fn errors_spread_in(
    snapshot: &SemanticSnapshot,
    literal: NodeId,
) -> impl Iterator<Item = TypeId> + '_ {
    super::snapshot_queries::direct_children(snapshot, literal)
        .into_iter()
        .filter_map(|member| spread_type(snapshot, member))
        .filter(|ty| is_an_error_type(snapshot, *ty))
}

fn spread_type(snapshot: &SemanticSnapshot, member: NodeId) -> Option<TypeId> {
    if super::snapshot_queries::kind_at(snapshot, member) != Some(syntax::SPREAD_ASSIGNMENT) {
        return None;
    }
    let source = *super::snapshot_queries::direct_children(snapshot, member).first()?;
    let ty = *snapshot.node_types.get(&source)?;
    Some(snapshot.polymorphic_this_constraint(ty).unwrap_or(ty))
}

/// Whether `ty` is `Error`, or a class or an interface that extends it.
pub(super) fn is_an_error_type(snapshot: &SemanticSnapshot, ty: TypeId) -> bool {
    let mut seen = FxHashSet::default();
    let mut pending = vec![ty];
    while let Some(ty) = pending.pop() {
        if !seen.insert(ty) {
            continue;
        }
        if provided(snapshot, ty).is_some_and(crate::hir::builtin::is_error) {
            return true;
        }
        pending.extend(snapshot.base_types.get(&ty).into_iter().flatten());
    }
    false
}

/// The object types of the program by what they are: a literal's own, and the
/// one a variable takes from it, are two records of one symbol with the same
/// properties.
struct Records<'a> {
    snapshot: &'a SemanticSnapshot,
    alike: FxHashMap<Shape<'a>, Vec<TypeId>>,
}

/// What two such records have in common that others rarely do.
type Shape<'a> = (
    Option<SymbolId>,
    Vec<(&'a PropertyKey, TypeId, Option<NodeId>)>,
);

impl<'a> Records<'a> {
    fn new(snapshot: &'a SemanticSnapshot) -> Self {
        let mut alike: FxHashMap<Shape, Vec<TypeId>> = FxHashMap::default();
        for ty in (0..=u32::MAX).map(TypeId).take(snapshot.types.len()) {
            if let Some(shape) = Self::shape(snapshot, ty) {
                alike.entry(shape).or_default().push(ty);
            }
        }
        Self { snapshot, alike }
    }

    fn shape(snapshot: &'a SemanticSnapshot, ty: TypeId) -> Option<Shape<'a>> {
        let record = snapshot.types.get(ty.0 as usize)?;
        let TypeKind::Object { properties } = &record.kind else {
            return None;
        };
        let properties = properties
            .iter()
            .map(|property| (&property.name, property.ty, property.declaration))
            .collect();
        Some((record.symbol, properties))
    }

    /// The types that are what `ty` is, in order.
    fn alike(&self, ty: TypeId) -> impl Iterator<Item = TypeId> + '_ {
        let kind = |ty: TypeId| &self.snapshot.types[ty.0 as usize].kind;
        Self::shape(self.snapshot, ty)
            .and_then(|shape| self.alike.get(&shape))
            .into_iter()
            .flatten()
            .copied()
            .filter(move |other| kind(*other) == kind(ty))
    }

    /// The first of the types that are what `literal` makes.
    fn made_by(&self, literal: NodeId) -> Option<TypeId> {
        self.alike(*self.snapshot.node_types.get(&literal)?).next()
    }
}

/// Take out of `properties` those of an error that `written` has not, and put
/// the rest in its order.
fn hold_what_is_written(properties: &mut Vec<PropertyRecord>, written: &[String]) {
    let place = |property: &PropertyRecord| {
        property
            .name
            .public_name()
            .and_then(|name| written.iter().position(|key| key == name))
    };
    properties.retain(|property| {
        place(property).is_some() || !property.name.public_name().is_some_and(an_error_has)
    });
    properties.sort_by_key(|property| place(property).unwrap_or(usize::MAX));
}

impl FuncBuilder<'_> {
    /// The keys the copy `literal` makes is given, in order.
    fn written_by_a_copy(&self, literal: NodeId) -> Vec<String> {
        let mut written: Vec<String> = Vec::new();
        for member in self.children(literal) {
            let keys = match spread_type(self.snapshot, member) {
                Some(ty) if is_an_error_type(self.snapshot, ty) => self
                    .children(member)
                    .first()
                    .map(|source| self.the_error_gives(*source, ty))
                    .unwrap_or_default(),
                Some(ty) => match self
                    .snapshot
                    .types
                    .get(ty.0 as usize)
                    .map(|record| &record.kind)
                {
                    Some(TypeKind::Object { properties }) => properties
                        .iter()
                        .filter_map(|property| property.name.public_name().map(str::to_owned))
                        .collect(),
                    _ => Vec::new(),
                },
                None => self
                    .member_key(member)
                    .and_then(|key| key.public_name().map(str::to_owned))
                    .into_iter()
                    .collect(),
            };
            for key in keys {
                if !written.contains(&key) {
                    written.push(key);
                }
            }
        }
        written
    }

    /// The keys the error `source`, held as `ty`, is known to have: those of its
    /// class where the source makes it, and otherwise those every error of `ty`
    /// has.
    pub(super) fn the_error_gives(&self, source: NodeId, ty: TypeId) -> Vec<String> {
        if made_by_new(self, source) == Some(ty) {
            self.keys_an_error_class_gives(ty).unwrap_or_default()
        } else {
            self.every_error_gives(ty)
        }
    }

    /// Why `member` of `ty`, a copy of an error, has no value: the reason to
    /// refuse a read of it, where it is one JavaScript does not copy.
    pub(super) fn missing_from_a_copy(
        &self,
        id: NodeId,
        ty: TypeId,
        member: &str,
    ) -> Option<Diagnostic> {
        (an_error_has(member) && self.snapshot.error_copies.contains(&ty)).then(|| {
            self.unsupported(
                id,
                &format!(
                    "`{member}` of a copy of an error, which the copy does not have: it is \
                     `undefined`, where its type says otherwise"
                ),
            )
        })
    }

    /// Refuse the copy `literal` makes of an error where its type requires what
    /// the copy has not.
    pub(super) fn a_copy_fits_its_type(
        &self,
        literal: NodeId,
        ty: TypeId,
    ) -> Result<(), Diagnostic> {
        if errors_spread_in(self.snapshot, literal).next().is_none() {
            return Ok(());
        }
        let written = self.written_by_a_copy(literal);
        let Some(TypeKind::Object { properties }) =
            self.snapshot.types.get(ty.0 as usize).map(|r| &r.kind)
        else {
            return Ok(());
        };
        let missing = properties.iter().find_map(|property| {
            let name = property.name.public_name()?;
            (an_error_has(name)
                && !written.iter().any(|key| key == name)
                && self.declares(ty, &PropertyKey::Name(name.to_owned())) != Declares::Optionally)
                .then_some(name)
        });
        match missing {
            Some(name) => Err(self.unsupported(
                literal,
                &format!(
                    "a copy of an error as a type that requires its `{name}`, which the copy does \
                     not have"
                ),
            )),
            None => Ok(()),
        }
    }

    /// Whether `{ ...source }`, of an error held as `from`, takes its `name`d
    /// property: always, for one no error has of itself.
    pub(super) fn a_copy_takes(&self, source: NodeId, from: TypeId, name: &PropertyKey) -> bool {
        let Some(name) = name.public_name().filter(|name| an_error_has(name)) else {
            return true;
        };
        !is_an_error_type(self.snapshot, from)
            || name == "name"
                && self
                    .the_error_gives(source, from)
                    .iter()
                    .any(|key| key == name)
    }
}
