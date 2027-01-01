//! What the program reads of the objects a table keeps.
//!
//! A `Map`, a `Set` or a record keeps its entries erased, and a read gives an
//! entry the table's own entry type back. An object of another layout may be
//! kept there: `set.has`, `Object.keys` of an entry and the entry read back at
//! the object's own type all go by the object. Only a field read by its
//! position in a type the object is not laid out as goes wrong, so
//! [`FuncBuilder::stored_in_another_layout`] asks here which types those are.
//!
//! An entry is followed from the table's entry type along the transfers
//! [`Bound`] knows. `Bound` does not look inside a table's own type, so a table
//! held at another entry type (`const wide: Set<{ a: number }> = entries`) is
//! assumed of every table whose entry type is related by its fields.

use std::collections::BTreeMap;

use rustc_hash::FxHashSet;

use super::{
    FuncBuilder, Hierarchy, HirType, ManagedType, NodeId, TypeId, TypeKind,
    access_family_flow::Bound, syntax,
};
use nts_semantic_schema::PropertyKey;

pub(super) struct TableReads {
    /// Where a value of each type a table is held at can go.
    flow: Bound,
    /// The types tables keep their entries at.
    entries: FxHashSet<TypeId>,
    /// The object types some code reads a field of by its position, in order.
    read: Vec<TypeId>,
}

impl TableReads {
    pub(super) fn collect(probe: &FuncBuilder<'_>, hierarchy: &Hierarchy) -> Self {
        let mut entries = FxHashSet::default();
        for ty in entry_types(probe) {
            entries.extend(instances(probe, hierarchy, ty));
        }
        let mut starts: Vec<_> = entries.iter().copied().collect();
        starts.sort_unstable();
        Self {
            flow: Bound::collect(probe, hierarchy, &starts, &BTreeMap::new()),
            entries,
            read: Readers::collect(probe, hierarchy),
        }
    }

    /// Whether some code reads a field of an object held at `ty`, there or at
    /// another type with its fields.
    pub(super) fn any_of(&self, probe: &FuncBuilder<'_>, ty: TypeId) -> bool {
        self.read
            .iter()
            .any(|&at| !is_opaque(probe, at) && may_be_one_table(probe, ty, at))
    }

    /// The types a field of an object kept in a table at `entry` may be read
    /// at. `None` where no table in the source names the entry type, whose uses
    /// are then not known.
    pub(super) fn of(&self, probe: &FuncBuilder<'_>, entry: TypeId) -> Option<Vec<TypeId>> {
        if !self.entries.contains(&entry) {
            return None;
        }
        let held: Vec<_> = self
            .entries
            .iter()
            .copied()
            .filter(|other| may_be_one_table(probe, entry, *other))
            .collect();
        Some(
            self.read
                .iter()
                .copied()
                .filter(|at| held.iter().any(|from| self.flow.reaches(*from, *at)))
                .collect(),
        )
    }
}

/// Whether a table of `entry` may be held as a table of `other`, or the
/// reverse: one of the two has the fields of the other, or names none.
fn may_be_one_table(probe: &FuncBuilder<'_>, entry: TypeId, other: TypeId) -> bool {
    entry == other
        || is_opaque(probe, other)
        || match kind(probe, other) {
            Some(TypeKind::Union(members) | TypeKind::Intersection(members)) => members
                .iter()
                .any(|member| may_be_one_table(probe, entry, *member)),
            _ => has_the_fields_of(probe, entry, other) || has_the_fields_of(probe, other, entry),
        }
}

fn kind<'a>(probe: &'a FuncBuilder<'_>, ty: TypeId) -> Option<&'a TypeKind> {
    Some(&probe.snapshot.types.get(ty.0 as usize)?.kind)
}

/// Whether a type names no field, so that any object may be held at it.
fn is_opaque(probe: &FuncBuilder<'_>, ty: TypeId) -> bool {
    match kind(probe, ty) {
        Some(TypeKind::Any | TypeKind::Unknown | TypeKind::NonPrimitive) => true,
        Some(TypeKind::Object { properties }) => {
            properties.is_empty() && !probe.snapshot.index_signatures.contains_key(&ty)
        }
        _ => false,
    }
}

/// Whether an object of type `from` has every field `to` requires.
fn has_the_fields_of(probe: &FuncBuilder<'_>, from: TypeId, to: TypeId) -> bool {
    let (Some(TypeKind::Object { properties: from }), Some(TypeKind::Object { properties: to })) =
        (kind(probe, from), kind(probe, to))
    else {
        return false;
    };
    let names: FxHashSet<&PropertyKey> = from.iter().map(|property| &property.name).collect();
    to.iter()
        .all(|property| property.optional || names.contains(&property.name))
}

/// Every type a table keeps its entries at.
///
/// The arguments of any record `Bound` cannot see inside are taken, not a
/// table's alone: a `Promise` or an iterator hands on what it was given. What
/// an iterator returns and is sent is `any` in every program, and no entry.
fn entry_types(probe: &FuncBuilder<'_>) -> Vec<TypeId> {
    let snapshot = probe.snapshot;
    let arguments = snapshot
        .type_arguments
        .iter()
        .filter(|(ty, _)| matches!(kind(probe, **ty), Some(TypeKind::Structured)))
        .flat_map(|(ty, arguments)| {
            let table = matches!(
                probe.represent(*ty),
                Some(HirType::Managed(
                    ManagedType::Map(..) | ManagedType::Set(_) | ManagedType::Table(..)
                ))
            );
            arguments
                .iter()
                .copied()
                .enumerate()
                .filter(move |(at, argument)| table || *at == 0 || !is_opaque(probe, *argument))
                .map(|(_, argument)| argument)
        });
    let values = snapshot
        .index_signatures
        .values()
        .flatten()
        .map(|signature| signature.value);
    arguments.chain(values).collect()
}

/// Every type a value written at `ty` may be typed by in some copy of the code:
/// the members of a union, and what a generic body's own names stand for.
fn instances(probe: &FuncBuilder<'_>, hierarchy: &Hierarchy, ty: TypeId) -> FxHashSet<TypeId> {
    let mut found = FxHashSet::default();
    let mut pending = vec![ty];
    while let Some(ty) = pending.pop() {
        if !found.insert(ty) {
            continue;
        }
        pending.extend(hierarchy.template_instances.get(&ty).into_iter().flatten());
        pending.extend(hierarchy.parameter_sources.get(&ty).into_iter().flatten());
        match kind(probe, ty) {
            Some(TypeKind::Union(members) | TypeKind::Intersection(members)) => {
                pending.extend(members);
            }
            // `this` in a class's own body is an object the body was called on,
            // and the call is a read of its own.
            Some(TypeKind::TypeParameter {
                constraint: Some(bound),
                is_this: false,
                ..
            }) => pending.push(*bound),
            _ => {}
        }
    }
    found
}

/// The types whose fields some code reads by their position.
struct Readers<'p, 's> {
    probe: &'p FuncBuilder<'s>,
    hierarchy: &'p Hierarchy,
    read: FxHashSet<TypeId>,
}

impl<'p, 's> Readers<'p, 's> {
    fn collect(probe: &'p FuncBuilder<'s>, hierarchy: &'p Hierarchy) -> Vec<TypeId> {
        let mut readers = Self {
            probe,
            hierarchy,
            read: FxHashSet::default(),
        };
        for index in 0..probe.snapshot.nodes.len() {
            if let Ok(index) = u32::try_from(index) {
                readers.site(NodeId(index));
            }
        }
        readers.published();
        let mut read: Vec<_> = readers
            .read
            .into_iter()
            .filter(|ty| matches!(kind(probe, *ty), Some(TypeKind::Object { .. })))
            // A type a cast of an erased value names keeps the value erased,
            // and its fields are found by the object there is.
            .filter(|ty| !hierarchy.cast_faces.contains(ty))
            .collect();
        read.sort_unstable();
        read
    }

    fn type_at(&self, at: NodeId) -> Option<TypeId> {
        self.probe.snapshot.node_types.get(&at).copied()
    }

    /// A field of the value of `at` is read, and nothing of what it holds.
    fn reads(&mut self, at: NodeId) {
        // A type is only ever added with all of its instances.
        if let Some(ty) = self.type_at(at).filter(|ty| !self.read.contains(ty)) {
            self.read.extend(instances(self.probe, self.hierarchy, ty));
        }
    }

    fn site(&mut self, at: NodeId) {
        let probe = self.probe;
        match probe.kind_of(at) {
            Some(
                syntax::PROPERTY_ACCESS_EXPRESSION
                | syntax::ELEMENT_ACCESS_EXPRESSION
                | syntax::SPREAD_ASSIGNMENT,
            ) => {
                if let Some(receiver) = probe.children(at).first() {
                    self.reads(*receiver);
                }
            }
            Some(syntax::OBJECT_BINDING_PATTERN) => self.reads(at),
            // `({ a } = value)` and `[{ a }] = values`: a pattern written as an
            // expression has the types of its targets, not of what it takes
            // apart.
            Some(syntax::BINARY_EXPRESSION) => {
                if let [left, operator, right] = probe.children(at).as_slice()
                    && probe.kind_of(*operator) == Some(syntax::EQUALS_TOKEN)
                    && self.is_a_pattern(*left)
                {
                    self.reads_through(self.type_at(*right));
                }
            }
            Some(syntax::FOR_OF_STATEMENT) => {
                if let Some([_, Some(target), Some(iterable), _]) = probe.child_slots::<4>(at)
                    && self.is_a_pattern(target)
                {
                    self.reads_through(self.type_at(iterable));
                }
            }
            _ => self.call(at),
        }
    }

    /// What a call does to its arguments beyond what the parameters' types
    /// carry along: `Bound` follows an argument to the type of its parameter.
    fn call(&mut self, at: NodeId) {
        let probe = self.probe;
        let snapshot = probe.snapshot;
        let Some(target) = snapshot.call_targets.get(&at) else {
            return;
        };
        let arguments = probe.arguments_of(at);
        // `Object.values(entry)` answers what every field holds at one type.
        if let Some(signature) = snapshot.signatures.get(target.signature.0 as usize) {
            for (argument, parameter) in arguments.iter().zip(&signature.parameters) {
                if instances(probe, self.hierarchy, parameter.ty)
                    .iter()
                    .any(|ty| snapshot.index_signatures.contains_key(ty))
                {
                    self.reads(*argument);
                }
            }
        }
        // A builtin written in TypeScript is given its arguments at the types
        // its own source names, which the call's signature does not.
        let Some(binding) = snapshot.source_builtin_calls.get(&at) else {
            return;
        };
        let receiver = binding
            .instance
            .then(|| {
                probe
                    .call_site(at)?
                    .member(probe)
                    .map(|member| member.receiver)
            })
            .flatten();
        let given = receiver.into_iter().chain(arguments);
        let parameters = probe
            .children(binding.function)
            .into_iter()
            .filter(|child| probe.kind_of(*child) == Some(syntax::PARAMETER));
        for (argument, parameter) in given.zip(parameters) {
            let names_a_field = self.type_at(parameter).is_none_or(|ty| {
                instances(probe, self.hierarchy, ty).iter().any(|ty| {
                    matches!(kind(probe, *ty), Some(TypeKind::Object { properties }) if !properties.is_empty())
                })
            });
            if names_a_field {
                self.reads_through(self.type_at(argument));
            }
        }
    }

    fn is_a_pattern(&self, target: NodeId) -> bool {
        matches!(
            self.probe.kind_of(self.probe.through_assertions(target)),
            Some(syntax::OBJECT_LITERAL_EXPRESSION | syntax::ARRAY_LITERAL_EXPRESSION)
        )
    }

    /// A caller outside the program reads a record it is given as a copy, made
    /// at the positions of the type the function is written to return.
    fn published(&mut self) {
        let snapshot = self.probe.snapshot;
        for (module, entry) in snapshot
            .modules
            .iter()
            .zip(super::module_exports::entry_modules(snapshot))
        {
            if !entry {
                continue;
            }
            for (_, symbol) in &module.exports {
                let Some(record) = snapshot.symbols.get(symbol.0 as usize) else {
                    continue;
                };
                let record = record
                    .aliased
                    .and_then(|to| snapshot.symbols.get(to.0 as usize))
                    .unwrap_or(record);
                for declaration in &record.declarations {
                    self.reads_through(self.type_at(*declaration));
                }
            }
        }
    }

    /// Everything a value of `ty` holds or answers is read, however deep.
    fn reads_through(&mut self, ty: Option<TypeId>) {
        let snapshot = self.probe.snapshot;
        let mut seen = FxHashSet::default();
        let mut pending: Vec<_> = ty.into_iter().collect();
        while let Some(ty) = pending.pop() {
            for ty in instances(self.probe, self.hierarchy, ty) {
                if !seen.insert(ty) {
                    continue;
                }
                self.read.insert(ty);
                pending.extend(snapshot.type_arguments.get(&ty).into_iter().flatten());
                pending.extend(
                    snapshot
                        .index_signatures
                        .get(&ty)
                        .into_iter()
                        .flatten()
                        .map(|signature| signature.value),
                );
                match kind(self.probe, ty) {
                    Some(TypeKind::Object { properties }) => {
                        pending.extend(properties.iter().map(|property| property.ty));
                    }
                    Some(TypeKind::Array(element)) => pending.push(*element),
                    Some(TypeKind::Tuple(tuple)) => pending.extend(&tuple.elements),
                    Some(TypeKind::Function(signature)) => {
                        pending.push(snapshot.signatures[signature.0 as usize].return_type);
                    }
                    _ => {}
                }
            }
        }
    }
}
