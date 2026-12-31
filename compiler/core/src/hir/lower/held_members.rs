//! What an object held at a type may have besides the type's members.
//!
//! A read that finds no member of a name answers `undefined` only where no
//! object behind the type has one (`keyed_fields.rs`). Which objects those are
//! is decided by the types alone, not by the flows the program was seen to
//! have: a flow nobody recorded would make a name look absent. An object that
//! arrives without an assertion was made at a type with every member this one
//! requires, and the checker typed the expression that made it, so its type is
//! among the program's.
//!
//! An object copied by a spread or a rest element, or read by a typed
//! `JSON.parse`, is laid out at the type it is held at. A member of the source
//! or of the text that type does not name has no slot and is left behind, and
//! the object does not say so. Nothing is known to be absent from one of these.

use nts_semantic_schema::{
    NodeId, PropertyKey, PropertyRecord, SemanticSnapshot, TypeId, TypeKind, syntax,
};
use rustc_hash::FxHashMap;

use super::{FuncBuilder, json_parse};

#[derive(Debug, Default)]
pub(super) struct HeldMembers {
    /// The object types of the program, in order.
    objects: Vec<TypeId>,
    /// Those with a member of each name, in order.
    with: FxHashMap<PropertyKey, Vec<TypeId>>,
    /// The types copies and parses are made at.
    at: Vec<TypeId>,
    /// One is made at a type the source does not settle.
    at_any: bool,
}

impl HeldMembers {
    pub(super) fn collect(probe: &FuncBuilder<'_>) -> Self {
        let mut held = Self::default();
        for at in (0..probe.snapshot.types.len()).filter_map(|at| u32::try_from(at).ok()) {
            let ty = TypeId(at);
            let Some(properties) = members(probe.snapshot, ty) else {
                continue;
            };
            held.objects.push(ty);
            for property in properties {
                held.with.entry(property.name.clone()).or_default().push(ty);
            }
        }
        for id in (0..probe.snapshot.nodes.len()).filter_map(|at| u32::try_from(at).ok()) {
            held.site(probe, NodeId(id));
        }
        held.at.sort_unstable();
        held.at.dedup();
        held
    }

    fn site(&mut self, probe: &FuncBuilder<'_>, id: NodeId) {
        match probe.kind_of(id) {
            // `{ ...source }`, and `({ a, ...rest } = source)`, whose rest is
            // made at the type of what it is written to.
            Some(syntax::SPREAD_ASSIGNMENT) => {
                let around = probe.syntactic_parent(id);
                for node in around.into_iter().chain(probe.children(id)) {
                    self.made_at(probe, node);
                }
            }
            Some(syntax::BINDING_ELEMENT) => {
                if let Some([Some(_), _, Some(name), _]) = probe.child_slots::<4>(id)
                    && probe
                        .syntactic_parent(id)
                        .and_then(|around| probe.kind_of(around))
                        == Some(syntax::OBJECT_BINDING_PATTERN)
                {
                    self.made_at(probe, name);
                }
            }
            Some(syntax::CALL_EXPRESSION) => {
                if let Some(target) = json_parse::typed_parse(probe, id) {
                    self.read_at(probe.snapshot, target);
                }
            }
            _ => {}
        }
    }

    fn made_at(&mut self, probe: &FuncBuilder<'_>, node: NodeId) {
        match probe.snapshot.node_types.get(&node) {
            Some(ty) => self.object(probe.snapshot, *ty),
            None => self.at_any = true,
        }
    }

    fn object(&mut self, snapshot: &SemanticSnapshot, ty: TypeId) {
        match snapshot.types.get(ty.0 as usize).map(|record| &record.kind) {
            Some(TypeKind::Object { .. }) => self.at.push(ty),
            Some(TypeKind::Union(members)) => {
                for member in members {
                    self.object(snapshot, *member);
                }
            }
            // `{ ...(given && { a }) }` copies nothing of what is no object.
            Some(
                TypeKind::Undefined | TypeKind::Null | TypeKind::Boolean | TypeKind::Literal(_),
            ) => {}
            _ => self.at_any = true,
        }
    }

    /// A parse makes an object at every object type its target holds.
    fn read_at(&mut self, snapshot: &SemanticSnapshot, target: TypeId) {
        let mut pending = vec![target];
        while let Some(ty) = pending.pop() {
            match snapshot.types.get(ty.0 as usize).map(|record| &record.kind) {
                Some(TypeKind::Object { properties }) if !self.at.contains(&ty) => {
                    self.at.push(ty);
                    pending.extend(properties.iter().map(|property| property.ty));
                    let entries = snapshot.index_signatures.get(&ty);
                    pending.extend(entries.into_iter().flatten().map(|entry| entry.value));
                }
                Some(TypeKind::Array(element)) => pending.push(*element),
                Some(TypeKind::Union(members)) => pending.extend(members),
                // Each call of a generic gives it a type of its own.
                Some(TypeKind::TypeParameter { .. }) => self.at_any = true,
                _ => {}
            }
        }
    }

    /// The types an object held as `face` may have been made at: those with every
    /// member `face` requires.
    pub(super) fn held_as(&self, snapshot: &SemanticSnapshot, face: TypeId) -> Vec<TypeId> {
        let mut required: Vec<&[TypeId]> = members(snapshot, face)
            .into_iter()
            .flatten()
            .filter(|property| !property.optional)
            .map(|property| self.with.get(&property.name).map_or(&[][..], Vec::as_slice))
            .collect();
        required.sort_unstable_by_key(|with| with.len());
        let Some((fewest, others)) = required.split_first() else {
            return self.objects.clone();
        };
        fewest
            .iter()
            .copied()
            .filter(|ty| others.iter().all(|with| with.binary_search(ty).is_ok()))
            .collect()
    }

    /// The object types of the program, in order.
    pub(super) fn objects(&self) -> &[TypeId] {
        &self.objects
    }

    /// Whether an object type of the program has a member of this name.
    pub(super) fn some_has(&self, ty: TypeId, name: &str) -> bool {
        self.with
            .get(&PropertyKey::Name(name.to_owned()))
            .is_some_and(|with| with.binary_search(&ty).is_ok())
    }

    /// Whether a copy or a parse, which may have left a member behind, may be
    /// held as `face`.
    pub(super) fn may_lack_some(&self, snapshot: &SemanticSnapshot, face: TypeId) -> bool {
        self.at_any || json_parse::may_be_held_as(snapshot, face, &self.at)
    }
}

fn members(snapshot: &SemanticSnapshot, ty: TypeId) -> Option<&[PropertyRecord]> {
    match &snapshot.types.get(ty.0 as usize)?.kind {
        TypeKind::Object { properties } => Some(properties),
        _ => None,
    }
}
