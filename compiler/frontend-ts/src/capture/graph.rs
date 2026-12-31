//! Follow reachable native type structure without recursive arena insertion.

use nts_frontend_tsrs::{self as native, Type};
use nts_semantic_schema::{
    Accessor, IndexSignature, Library, MemberKind, NodeKind, PropertyRecord, SignatureId,
    SnapshotError, SymbolFlags, TupleElementKind, TupleType, TypeId, TypeKind, syntax,
};
use rustc_hash::{FxHashMap, FxHashSet};

use super::{Capture, arena_index, member_demands::MemberDemands, symbols::required_text};

#[cfg(test)]
#[path = "graph_test.rs"]
mod tests;

impl<'p> Capture<'p, '_> {
    pub(super) fn expand_types(&mut self, seeds: Vec<TypeId>) -> Result<(), SnapshotError> {
        let allowance = seeds.len().saturating_mul(16).max(4096);
        self.expand_types_with_allowance(seeds, allowance)
    }

    /// Captured well-known types from an earlier checker are already complete.
    fn queued_native_type(&self, id: TypeId) -> Option<nts_frontend_tsrs::Type<'p>> {
        (id.0 as usize)
            .checked_sub(self.first_type)
            .map(|index| self.type_work[index])
    }

    fn expand_types_with_allowance(
        &mut self,
        seeds: Vec<TypeId>,
        allowance: usize,
    ) -> Result<(), SnapshotError> {
        // Explicit native overloads can have distinct inline parameter types
        // behind one callable type. Follow only their already-owned syntax
        // edges when that callable is actually reached, through the same
        // charged expansion queue as every other type dependency.
        let native_parameters = native_parameter_demands(&self.snapshot, self.first_node)?;
        let mut work = seeds;
        let mut members = self.member_demands(&mut work);
        let mut expanded = FxHashSet::default();
        let mut next = 0;
        let mut decomposed = 0;
        let mut forms = Vec::new();
        let mut deferred_forms = FxHashSet::default();
        let mut form_level = None;
        let mut active_forms = FxHashSet::default();
        let mut storage = StorageDemands::default();
        loop {
            let storage_id = storage.pending.pop();
            let Some(&id) = storage_id.as_ref().or_else(|| work.get(next)) else {
                // Concrete contracts get the whole first pass. Own generic
                // declarations advance breadth-first for three levels, never
                // the closure of fresh instantiations. Their ordinary member,
                // callable and storage edges belong to the current level.
                let level = form_level.map_or(0, |level| level + 1);
                if forms.is_empty() || level == 3 {
                    break;
                }
                work = std::mem::take(&mut forms);
                active_forms = work.iter().copied().collect();
                next = 0;
                form_level = Some(level);
                continue;
            };
            if storage_id.is_none() {
                next += 1;
            }
            let Some(ty) = self.queued_native_type(id) else {
                continue;
            };
            // Protocol requirements can reach an already expanded owner via
            // a union, constraint or iterator factory's return. Reopen that
            // same slot, under the same service budget, only for new demand.
            let new_members = members.take_pending(id, ty.kind());
            if storage_id.is_some()
                && (expanded.contains(&id)
                    || !matches!(
                        self.snapshot.types[id.0 as usize].kind,
                        TypeKind::Unsupported { .. } | TypeKind::Structured
                    ))
            {
                self.follow_storage(id, &mut storage);
            }
            // A generic signature's shallow return can be requested later by
            // a real call contract, syntax fact or member. It remains eligible
            // until an actual expansion enters `expanded` below.
            if (!new_members
                && !matches!(
                    self.snapshot.types[id.0 as usize].kind,
                    TypeKind::Unsupported { .. } | TypeKind::Structured
                ))
                || matches!(
                    ty.kind(),
                    native::TypeKind::Other | native::TypeKind::Literal
                )
            {
                continue;
            }
            // A deferred form can occur again in the concrete queue. That is
            // not an expansion: marking it done there would suppress its later
            // form pass, depending on how many paths reached the same type.
            if !expanded.insert(id) && !new_members {
                continue;
            }
            if decomposed >= allowance {
                self.record_exhausted_budget(allowance);
                break;
            }
            // Charge before every native service, including generic-form
            // classification/argument queries which can discover a fresh
            // provided-container instantiation without expanding its members.
            // Owned-edge-only replay above performs no native service.
            decomposed += 1;
            #[cfg(test)]
            self.type_query_trace.push(TypeQuery::Service(id));
            // Copied class methods need the finite contracts of carried
            // iteration/result types even at their owner's parameters. The
            // member boundary below already promises these shapes; applying
            // generic deferral first would hide them from ABI substitution.
            // Generic signatures still leave their unused returns shallow.
            let carried = self.snapshot.types[id.0 as usize]
                .symbol
                .is_some_and(|symbol| carries_members(&self.snapshot.symbols[symbol.0 as usize]));
            if !carried
                && !members.contains(id)
                && generic_form(ty)
                && (!active_forms.contains(&id) || !self.declares_form(id, ty))
            {
                self.record_arguments(id, ty, &mut work)?;
                self.snapshot.types[id.0 as usize].kind = TypeKind::Structured;
                if self.member_boundary(id) == MemberBoundary::Provided {
                    self.follow_storage(id, &mut storage);
                }
                if self.declares_form(id, ty) {
                    expanded.remove(&id);
                    if deferred_forms.insert(id) {
                        forms.push(id);
                    }
                }
                continue;
            }
            let mut discoveries = Vec::new();
            let kind = self.expand_type(id, ty, &mut discoveries, &mut members)?;
            members.follow(id, &kind, &self.snapshot, &mut discoveries);
            self.snapshot.types[id.0 as usize].kind = kind;
            if matches!(
                self.snapshot.types[id.0 as usize].kind,
                TypeKind::Function(_)
            ) && let Some(parameters) = native_parameters.get(&id)
            {
                discoveries.extend(parameters);
            }
            if storage_id.is_some() || self.member_boundary(id) == MemberBoundary::Provided {
                self.follow_storage(id, &mut storage);
            }
            // An expanded form promises the contracts of the members it
            // publishes. Do not spend another form level on their arrays,
            // unions, callables or parameters: the last level would otherwise
            // leave those reachable arena slots unrequested. Newly discovered
            // generic declarations still defer through `active_forms` above.
            work.extend(discoveries);
        }
        Ok(())
    }

    fn record_exhausted_budget(&mut self, allowance: usize) {
        #[cfg(test)]
        self.type_query_trace.push(TypeQuery::Exhausted);
        self.type_budget_exhausted = true;
        self.snapshot.diagnostics.push(nts_diagnostics::Diagnostic {
            severity: nts_diagnostics::Severity::Warning,
            code: "NTS0003".into(),
            message: format!("the type graph is partial: native capture stopped at its budget of {allowance} types"),
            primary: nts_diagnostics::Location { file: nts_diagnostics::SourceId(0), span: nts_diagnostics::Span::new(0, 0) },
            labels: Vec::new(),
        });
    }

    /// Provided containers need their payload's storage shape for
    /// `provided_representation`/`slot_for`, including anonymous fields, unions
    /// and arrays. These ABI dependencies use the same expansion/budget loop;
    /// they do not consume another generic-form level or open library members.
    fn follow_storage(&mut self, id: TypeId, storage: &mut StorageDemands) {
        if !storage.followed.insert(id) {
            return;
        }
        #[cfg(test)]
        self.type_query_trace.push(TypeQuery::Owned(id));
        let record = &self.snapshot.types[id.0 as usize];
        let mut dependencies = Vec::new();
        match &record.kind {
            TypeKind::Structured if self.member_boundary(id) == MemberBoundary::Provided => {
                dependencies.extend(self.snapshot.type_arguments.get(&id).into_iter().flatten());
            }
            TypeKind::Array(element) => dependencies.push(element),
            TypeKind::Tuple(tuple) => dependencies.extend(&tuple.elements),
            TypeKind::Union(parts) | TypeKind::Intersection(parts) => {
                dependencies.extend(parts);
            }
            TypeKind::Object { properties } => {
                dependencies.extend(properties.iter().map(|property| &property.ty));
            }
            TypeKind::Function(signature) => {
                let signature = &self.snapshot.signatures[signature.0 as usize];
                dependencies.extend(signature.parameters.iter().map(|parameter| &parameter.ty));
                dependencies.extend(signature.this_type.as_ref());
                // A generic callable's unused return remains shallow even when
                // the callable itself is stored in a payload.
                if signature.type_parameters.is_empty() {
                    dependencies.push(&signature.return_type);
                }
            }
            _ => {}
        }
        dependencies.extend(self.snapshot.base_types.get(&id).into_iter().flatten());
        for index in self
            .snapshot
            .index_signatures
            .get(&id)
            .into_iter()
            .flatten()
        {
            dependencies.extend([&index.key, &index.value]);
        }
        for &dependency in dependencies {
            // A named program class/interface still follows the three form
            // levels. Its members are not an anonymous storage wrapper.
            if !self.has_nominal_declaration(dependency) && storage.requested.insert(dependency) {
                storage.pending.push(dependency);
            }
        }
    }

    fn reached_type(
        &mut self,
        ty: Type<'p>,
        work: &mut Vec<TypeId>,
    ) -> Result<TypeId, SnapshotError> {
        let id = self.intern_type(ty)?;
        work.push(id);
        Ok(id)
    }

    fn reached_types(
        &mut self,
        types: impl IntoIterator<Item = Type<'p>>,
        work: &mut Vec<TypeId>,
    ) -> Result<Vec<TypeId>, SnapshotError> {
        types
            .into_iter()
            .map(|ty| self.reached_type(ty, work))
            .collect()
    }

    fn expand_type(
        &mut self,
        id: TypeId,
        ty: Type<'p>,
        work: &mut Vec<TypeId>,
        members: &mut MemberDemands,
    ) -> Result<TypeKind, SnapshotError> {
        use native::TypeKind as N;

        #[cfg(test)]
        self.type_query_trace.push(TypeQuery::Expansion(id));
        let unsupported = || TypeKind::Unsupported {
            rendered: format!(
                "a native {:?} type without its required semantic data",
                ty.kind()
            ),
        };
        Ok(match ty.kind() {
            N::Union => match ty.constituents() {
                Some(parts) => TypeKind::Union(self.reached_types(parts, work)?),
                None => unsupported(),
            },
            N::Intersection => match ty.constituents() {
                Some(parts) => TypeKind::Intersection(self.reached_types(parts, work)?),
                None => unsupported(),
            },
            N::TypeParameter => match ty.type_parameter() {
                Some(parameter) => TypeKind::TypeParameter {
                    name: required_text(parameter.name, "type parameter name")?.to_owned(),
                    is_this: parameter.is_this,
                    constraint: match parameter.constraint {
                        Some(ty) => Some(self.reached_type(ty, work)?),
                        None => None,
                    },
                },
                None => unsupported(),
            },
            N::Conditional => match ty.conditional() {
                Some(conditional) => TypeKind::Conditional {
                    check: self.reached_type(conditional.check, work)?,
                    extends: self.reached_type(conditional.extends, work)?,
                    true_type: Some(self.reached_type(conditional.true_type, work)?),
                    false_type: Some(self.reached_type(conditional.false_type, work)?),
                },
                None => unsupported(),
            },
            N::IndexedAccess => match ty.indexed_access() {
                Some(indexed) => TypeKind::IndexedAccess {
                    object: self.reached_type(indexed.object, work)?,
                    index: self.reached_type(indexed.index, work)?,
                },
                None => unsupported(),
            },
            N::KeyOf => match ty.keyed() {
                Some(of) => TypeKind::KeyOf(self.reached_type(of, work)?),
                None => unsupported(),
            },
            N::Template => match ty.template() {
                Some(template) => TypeKind::TemplateLiteral {
                    texts: template
                        .texts
                        .into_iter()
                        .map(|text| required_text(text, "template type segment").map(str::to_owned))
                        .collect::<Result<_, _>>()?,
                    types: self.reached_types(template.types, work)?,
                },
                None => unsupported(),
            },
            N::Object | N::Reference | N::Tuple => self.expand_object(id, ty, work, members)?,
            _ => unsupported(),
        })
    }

    fn expand_object(
        &mut self,
        id: TypeId,
        ty: Type<'p>,
        work: &mut Vec<TypeId>,
        members: &mut MemberDemands,
    ) -> Result<TypeKind, SnapshotError> {
        if let Some(tuple) = ty.tuple() {
            return Ok(TypeKind::Tuple(TupleType {
                elements: self.reached_types(tuple.elements, work)?,
                element_flags: tuple
                    .element_flags
                    .into_iter()
                    .map(|kind| match kind {
                        native::TupleElementKind::Required => TupleElementKind::Required,
                        native::TupleElementKind::Optional => TupleElementKind::Optional,
                        native::TupleElementKind::Rest => TupleElementKind::Rest,
                        native::TupleElementKind::Variadic => TupleElementKind::Variadic,
                    })
                    .collect(),
                fixed_length: arena_index(tuple.fixed_length)?,
                readonly: tuple.readonly,
            }));
        }
        let arguments = self.record_arguments(id, ty, work)?;
        if ty.is_array() {
            return Ok(match arguments.first() {
                Some(element) => TypeKind::Array(*element),
                None => TypeKind::Unsupported {
                    rendered: "a native array without its element type".into(),
                },
            });
        }
        let boundary = self.member_boundary(id);
        if boundary == MemberBoundary::Provided {
            return Ok(TypeKind::Structured);
        }
        if let Some(signature) = self.callable(ty, work)? {
            return Ok(TypeKind::Function(signature));
        }
        if boundary == MemberBoundary::Library && !self.supplied_record(ty) {
            return Ok(TypeKind::Structured);
        }
        let bases = self.reached_types(ty.bases(), work)?;
        if !bases.is_empty() {
            self.snapshot.base_types.insert(id, bases);
        }
        let mut indexes = Vec::new();
        for index in ty.index_signatures() {
            indexes.push(IndexSignature {
                key: self.reached_type(index.key, work)?,
                value: self.reached_type(index.value, work)?,
                readonly: index.readonly,
            });
        }
        if !indexes.is_empty() {
            self.snapshot.index_signatures.insert(id, indexes);
        }
        Ok(TypeKind::Object {
            properties: self.object_properties(id, ty, boundary, work, members)?,
        })
    }

    fn object_properties(
        &mut self,
        id: TypeId,
        ty: Type<'p>,
        boundary: MemberBoundary,
        work: &mut Vec<TypeId>,
        members: &mut MemberDemands,
    ) -> Result<Vec<PropertyRecord>, SnapshotError> {
        let own: Vec<_> = ty
            .symbol()
            .into_iter()
            .flat_map(nts_frontend_tsrs::Symbol::declarations)
            .collect();
        let mut properties = Vec::new();
        // Only a supplied record passes the library boundary to here.
        let carried = boundary == MemberBoundary::Library
            || self.snapshot.types[id.0 as usize]
                .symbol
                .is_some_and(|symbol| carries_members(&self.snapshot.symbols[symbol.0 as usize]));
        for property in ty.properties() {
            let name = self.property_key(property.name)?;
            let demanded = members.demands(id, &name, &self.snapshot);
            let declaration = property
                .declarations
                .iter()
                .find_map(|node| self.nodes.get(node).copied());
            let own = property.declarations.iter().any(|node| {
                let mut at = node.parent();
                while let Some(parent) = at {
                    if own.contains(&parent) {
                        return true;
                    }
                    at = parent.parent();
                }
                false
            });
            // A source subclass owns its storage and declarations, not every
            // inherited ES API. Reopening all those generic method contracts
            // at each subclass also opens their fresh receiver instantiations.
            // Actual syntax/call demands still reach the same shallow slot.
            let inherited_es = !carried
                && !demanded
                && !own
                && declaration.is_none()
                && !property.declarations.is_empty()
                && property.declarations.iter().all(|node| {
                    Library::of_path(node.source_file().path().as_str()) == Some(Library::Es)
                });
            let member_type = if boundary == MemberBoundary::ForeignMembers || inherited_es {
                self.shallow_type(property.ty)?
            } else {
                self.reached_type(property.ty, work)?
            };
            members.follow_member(id, &name, member_type, &self.snapshot, work);
            properties.push(PropertyRecord {
                name,
                ty: member_type,
                readonly: property.readonly,
                optional: property.optional,
                declaration,
                kind: match property.kind {
                    native::PropertyKind::Field => MemberKind::Field,
                    native::PropertyKind::Method => MemberKind::Method,
                    native::PropertyKind::Getter => MemberKind::Accessor(Accessor::Get),
                    native::PropertyKind::Setter => MemberKind::Accessor(Accessor::Set),
                    native::PropertyKind::GetterSetter => MemberKind::Accessor(Accessor::GetSet),
                },
                own,
            });
        }
        Ok(properties)
    }

    fn callable(
        &mut self,
        ty: Type<'p>,
        work: &mut Vec<TypeId>,
    ) -> Result<Option<SignatureId>, SnapshotError> {
        for (kind, construct) in [
            (native::SignatureKind::Call, false),
            (native::SignatureKind::Construct, true),
        ] {
            if let Some(signature) = ty.signatures(kind).first().copied() {
                let signature = self.intern_signature(signature, construct)?;
                let record = &self.snapshot.signatures[signature.0 as usize];
                work.extend(record.parameters.iter().map(|parameter| parameter.ty));
                let returned = record.return_type;
                let generic = !record.type_parameters.is_empty();
                if !generic {
                    work.push(returned);
                }
                work.extend(record.type_parameters.iter().copied());
                work.extend(record.this_type);
                work.extend(
                    record
                        .type_predicate
                        .as_ref()
                        .and_then(|predicate| predicate.narrowed_to),
                );
                if generic
                    && matches!(
                        &self.snapshot.types[returned.0 as usize].kind,
                        TypeKind::Unsupported { rendered }
                            if rendered == "a native type whose graph has not been requested"
                    )
                {
                    // An uninstantiated generic contract records a shallow
                    // return. Resolving it here can generate fresh FlatArray
                    // instantiations forever. Reached call contracts seed their
                    // actual returns separately; a subsequent request reopens
                    // this slot through the same worklist eligibility rule.
                    self.snapshot.types[returned.0 as usize].kind = TypeKind::Structured;
                }
                return Ok(Some(signature));
            }
        }
        Ok(None)
    }

    fn record_arguments(
        &mut self,
        id: TypeId,
        ty: Type<'p>,
        work: &mut Vec<TypeId>,
    ) -> Result<Vec<TypeId>, SnapshotError> {
        #[cfg(test)]
        self.type_query_trace.push(TypeQuery::Arguments(id));
        let Some(reference) = ty.reference() else {
            return Ok(Vec::new());
        };
        // Carried dispatch is the current consumer of this fact. Do not add
        // unused arity metadata to every other library/program reference.
        if nts_semantic_schema::iteration_protocol_of(&self.snapshot, id).is_some()
            && let Some(count) = reference.declared_parameter_count
        {
            self.snapshot
                .reference_parameter_counts
                .insert(id, super::arena_index(count)?);
        }
        let arguments = self.reached_types(reference.arguments, work)?;
        self.snapshot.type_arguments.insert(id, arguments.clone());
        Ok(arguments)
    }

    /// The existing builder's single member boundary. Arrays and tuples are
    /// handled before this call: their library declaration never hides their
    /// element storage. Every other object enters through this decision.
    fn member_boundary(&self, id: TypeId) -> MemberBoundary {
        let Some(symbol_id) = self.snapshot.types[id.0 as usize].symbol else {
            return MemberBoundary::Expand;
        };
        let symbol = &self.snapshot.symbols[symbol_id.0 as usize];
        if !self.snapshot.implements_its_own(symbol_id)
            && matches!(
                symbol.name.public_name(),
                Some(
                    "Promise"
                        | "Map"
                        | "ReadonlyMap"
                        | "Set"
                        | "ReadonlySet"
                        | "Generator"
                        | "AsyncGenerator"
                        | "Date"
                )
            )
        {
            return MemberBoundary::Provided;
        }
        if symbol.declarations.is_empty() && !carries_members(symbol) {
            return MemberBoundary::Library;
        }
        let foreign_class = symbol.declarations.iter().any(|id| {
            self.snapshot.nodes[id.0 as usize]
                .native
                .as_deref()
                .is_some_and(|native| native.class.is_some() || native.protocol.is_some())
        });
        let declared_module = symbol.flags.contains(SymbolFlags::MODULE)
            && !symbol.declarations.is_empty()
            && symbol.declarations.iter().all(|id| {
                let node = &self.snapshot.nodes[id.0 as usize];
                nts_semantic_schema::reachability::is_declaration_file(
                    self.snapshot.sources[node.origin.location.file.0 as usize]
                        .display_path
                        .as_str(),
                )
            });
        if foreign_class || declared_module {
            MemberBoundary::ForeignMembers
        } else {
            MemberBoundary::Expand
        }
    }

    /// Whether `ty` is a record of a library namespace these files supply: an
    /// interface of it with data members alone, as `Temporal.OverflowOptions`.
    /// Its values are the program's own objects. An interface with methods is
    /// a class's instance or constructor, which the files' class stands for.
    fn supplied_record(&self, ty: Type<'p>) -> bool {
        let Some(namespaces) = self.supplied else {
            return false;
        };
        let Some(symbol) = ty.symbol() else {
            return false;
        };
        let owner = std::iter::successors(symbol.owner(), |owner| owner.owner()).last();
        owner.is_some_and(|owner| {
            owner.global_bindings().value
                && matches!(owner.name(), native::SymbolName::Plain(name)
                    if name.utf8().is_some_and(|name| namespaces.contains(name)))
        }) && ty
            .properties()
            .iter()
            .all(|property| property.kind == native::PropertyKind::Field)
    }

    fn declares_form(&self, id: TypeId, ty: Type<'p>) -> bool {
        self.has_nominal_declaration(id)
            && ty.reference().is_some_and(|reference| {
                reference
                    .arguments
                    .iter()
                    .all(|arg| arg.kind() == native::TypeKind::TypeParameter)
            })
    }

    fn has_nominal_declaration(&self, id: TypeId) -> bool {
        self.snapshot.types[id.0 as usize]
            .symbol
            .is_some_and(|symbol| {
                self.snapshot.symbols[symbol.0 as usize]
                    .declarations
                    .iter()
                    .any(|id| {
                        matches!(
                            self.snapshot.nodes[id.0 as usize].kind,
                            NodeKind::Syntax(
                                syntax::CLASS_DECLARATION
                                    | syntax::CLASS_EXPRESSION
                                    | syntax::INTERFACE_DECLARATION
                            )
                        )
                    })
            })
    }
}

/// Parameter edges from explicitly native method declarations, grouped once
/// by the callable type capture already owns. Building this index performs no
/// checker query and makes no new root; unreferenced library methods remain
/// shallow. Discovery order follows source nodes and written parameters.
fn native_parameter_demands(
    snapshot: &nts_semantic_schema::SemanticSnapshot,
    first_node: usize,
) -> Result<FxHashMap<TypeId, Vec<TypeId>>, SnapshotError> {
    let mut demands: FxHashMap<TypeId, Vec<TypeId>> = FxHashMap::default();
    let mut seen = FxHashSet::default();
    for (index, node) in snapshot.nodes.iter().enumerate().skip(first_node) {
        if !matches!(
            node.kind,
            NodeKind::Syntax(syntax::METHOD_SIGNATURE | syntax::METHOD_DECLARATION)
        ) || node
            .native
            .as_ref()
            .is_none_or(|native| native.symbol.is_none())
        {
            continue;
        }
        let id = nts_semantic_schema::NodeId(super::arena_index(index)?);
        let Some(&callable) = snapshot.node_types.get(&id) else {
            continue;
        };
        for parameter in nts_semantic_schema::walk::children(snapshot, id) {
            if nts_semantic_schema::walk::kind_of(snapshot, parameter) != Some(syntax::PARAMETER) {
                continue;
            }
            if let Some(&ty) = snapshot.node_types.get(&parameter)
                && seen.insert((callable, ty))
            {
                demands.entry(callable).or_default().push(ty);
            }
        }
    }
    Ok(demands)
}

/// Pending storage edges and already followed owned shapes are separate from
/// native expansion: a shape reached earlier can acquire an ABI demand later
/// without querying it twice or losing that newly required dependency.
#[derive(Default)]
struct StorageDemands {
    pending: Vec<TypeId>,
    requested: FxHashSet<TypeId>,
    followed: FxHashSet<TypeId>,
}

/// Test-only observations at the actual service/argument/expansion boundaries.
/// No native query or extra checker work is performed by the observer.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TypeQuery {
    Service(TypeId),
    Arguments(TypeId),
    Expansion(TypeId),
    Owned(TypeId),
    Exhausted,
}

/// The explicit library contracts whose members lowering already consumes.
fn carries_members(symbol: &nts_semantic_schema::SymbolRecord) -> bool {
    matches!(
        symbol.name.public_name(),
        Some("PromiseWithResolvers" | "IteratorYieldResult" | "IteratorReturnResult")
    ) || symbol
        .name
        .public_name()
        .is_some_and(nts_semantic_schema::is_an_iteration_protocol)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MemberBoundary {
    Expand,
    /// Owned by another program/library; callable contracts are still needed.
    Library,
    /// nts already supplies its storage and behaviour; only arguments matter.
    Provided,
    /// Record foreign members without traversing an entire framework.
    ForeignMembers,
}

fn generic_form(ty: Type<'_>) -> bool {
    fn mentions_parameter(ty: Type<'_>, depth: u8) -> bool {
        if depth > 8 {
            return false;
        }
        match ty.kind() {
            native::TypeKind::TypeParameter => true,
            native::TypeKind::Union => ty.constituents().is_some_and(|parts| {
                parts
                    .into_iter()
                    .any(|part| mentions_parameter(part, depth + 1))
            }),
            _ => false,
        }
    }
    if ty.is_array() || ty.kind() == native::TypeKind::Tuple {
        return false;
    }
    ty.reference().is_some_and(|reference| {
        reference
            .arguments
            .into_iter()
            .any(|arg| mentions_parameter(arg, 0))
    })
}
