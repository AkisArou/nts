//! Source identities behind the descriptor's implicit calls. Built before
//! throw analysis and shared with descriptor selection and conversion lowering,
//! so an implicit call cannot select a different exception entry in each phase.

use std::{cell::RefCell, collections::BTreeSet, rc::Rc, sync::Arc};

use nts_semantic_schema::{NodeId, PropertyKey, SemanticSnapshot, TypeId, TypeKind};
use rustc_hash::{FxHashMap, FxHashSet};

use super::super::{
    FuncBuilder, Hierarchy, HirType, ManagedType, MemberKey, MethodAccessor, Reached, syntax,
};

#[derive(Default)]
pub(in crate::hir::lower) struct Plan {
    pub targets: Vec<Target>,
    pub indirect_calls: bool,
    by_class: FxHashMap<TypeId, Option<usize>>,
    error_getters: FxHashMap<TypeId, [Option<usize>; 2]>,
    error_message_owners: RefCell<BTreeSet<TypeId>>,
    setter_only: FxHashSet<TypeId>,
    all: Rc<[usize]>,
    by_type: RefCell<FxHashMap<TypeId, Rc<[usize]>>>,
    sites: FxHashMap<NodeId, Rc<[usize]>>,
    raising_entries: RefCell<FxHashMap<Vec<usize>, Arc<[String]>>>,
}

pub(in crate::hir::lower) struct Target {
    pub declaration: NodeId,
    pub symbol: u32,
    pub name: String,
    pub getter: bool,
}

pub(in crate::hir::lower) enum ClassTarget<'a> {
    Default,
    Unavailable,
    SetterOnly,
    Method(&'a Target),
}

impl Target {
    pub(in crate::hir::lower) fn entry_name(&self, raises: bool) -> String {
        if raises {
            format!("{}{}", self.name, super::super::RAISING_SUFFIX)
        } else {
            self.name.clone()
        }
    }
}

impl Plan {
    /// Possible raising entries, shared across conversions with the same source
    /// candidates. This is not availability: only `Program::printed` settles
    /// which of these functions actually exists and is a descriptor callback.
    pub(in crate::hir::lower) fn raising_entries(
        &self,
        candidates: &[usize],
        throwing: &FxHashSet<u32>,
    ) -> Arc<[String]> {
        if let Some(entries) = self.raising_entries.borrow().get(candidates) {
            return entries.clone();
        }
        let entries: Arc<[String]> = candidates
            .iter()
            .filter_map(|at| {
                let target = &self.targets[*at];
                throwing
                    .contains(&target.symbol)
                    .then(|| target.entry_name(true))
            })
            .collect::<Vec<_>>()
            .into();
        self.raising_entries
            .borrow_mut()
            .insert(candidates.to_vec(), entries.clone());
        entries
    }

    pub(in crate::hir::lower) fn new(probe: &FuncBuilder<'_>) -> Self {
        Self::for_member(
            probe,
            "toString",
            super::super::primitive_conversion::conversion_inputs,
        )
    }

    pub(in crate::hir::lower) fn for_member(
        probe: &FuncBuilder<'_>,
        member: &'static str,
        inputs: fn(&FuncBuilder<'_>, NodeId) -> Vec<NodeId>,
    ) -> Self {
        let mut plan = Self {
            indirect_calls: probe.snapshot.symbols.iter().any(|symbol| {
                symbol.name.is_name(member)
                    && symbol.declarations.iter().any(|&declaration| {
                        let kind = probe.kind_of(declaration);
                        probe.declared_in_program_source(declaration)
                            && (matches!(
                                kind,
                                Some(
                                    super::super::syntax::PROPERTY_ASSIGNMENT
                                        | super::super::syntax::SHORTHAND_PROPERTY_ASSIGNMENT
                                        | super::super::syntax::PROPERTY_DECLARATION
                                        | super::super::syntax::GET_ACCESSOR
                                )
                            ) || (kind == Some(syntax::METHOD_DECLARATION)
                                && probe.is_a_literal_method(declaration)))
                    })
            }),
            ..Self::default()
        };
        plan.collect_targets(probe, member);
        plan.all = (0..plan.targets.len()).collect::<Vec<_>>().into();
        if plan.targets.is_empty() {
            return plan;
        }
        for (at, _) in probe.snapshot.nodes.iter().enumerate() {
            let Ok(at) = u32::try_from(at) else {
                break;
            };
            let node = NodeId(at);
            let mut targets: Rc<[usize]> = Rc::default();
            for input in inputs(probe, node) {
                let found = probe.snapshot.node_types.get(&input).map_or_else(
                    || plan.all.clone(),
                    |ty| plan.for_type(probe.snapshot, probe.hierarchy, *ty),
                );
                if targets.is_empty() || found.len() == plan.all.len() {
                    targets = found;
                } else if !found.is_empty() && !Rc::ptr_eq(&targets, &found) {
                    targets = targets
                        .iter()
                        .chain(found.iter())
                        .copied()
                        .collect::<BTreeSet<_>>()
                        .into_iter()
                        .collect::<Vec<_>>()
                        .into();
                }
            }
            if !targets.is_empty() {
                plan.sites.insert(node, targets);
            }
        }
        plan
    }

    fn collect_error_getters(
        &mut self,
        probe: &FuncBuilder<'_>,
        classes: Vec<TypeId>,
        declarations: &FxHashMap<NodeId, u32>,
        named: &mut FxHashMap<String, usize>,
    ) {
        for ty in classes {
            if probe.hierarchy.faces.contains(&ty) || !probe.hierarchy.is_an_error(ty) {
                continue;
            }
            let getters = ["name", "message"].map(|member| {
                let property = PropertyKey::Name(member.to_owned());
                let declared = probe.member_declaration(ty, &property)?;
                let symbol = probe
                    .member_symbol(declared)
                    .or_else(|| declarations.get(&declared).copied())?;
                // A paired property can have its setter as the primary
                // declaration. A data property, in contrast, hides the getter.
                let declaration = match probe.kind_of(declared) {
                    Some(syntax::GET_ACCESSOR) => declared,
                    Some(syntax::SET_ACCESSOR) => probe
                        .snapshot
                        .symbols
                        .get(symbol as usize)?
                        .declarations
                        .iter()
                        .copied()
                        .find(|at| probe.kind_of(*at) == Some(syntax::GET_ACCESSOR))?,
                    _ => return None,
                };
                let symbol = probe.member_symbol(declaration).unwrap_or(symbol);
                let key = MemberKey::get(property);
                let owner = probe.hierarchy.declaring(ty, &key)?;
                let owner = probe.hierarchy.name.get(&owner)?;
                let name = format!("{owner}#{}", key.emitted_name());
                Some(*named.entry(name.clone()).or_insert_with(|| {
                    let at = self.targets.len();
                    self.targets.push(Target {
                        declaration,
                        symbol,
                        name,
                        getter: true,
                    });
                    at
                }))
            });
            if getters.iter().any(Option::is_some) {
                self.error_getters.insert(ty, getters);
            }
        }
    }

    pub(super) fn has_error_getters(&self) -> bool {
        !self.error_getters.is_empty()
    }

    fn collect_targets(&mut self, probe: &FuncBuilder<'_>, member: &str) {
        let key = super::super::MemberKey::named(member);
        let getter = super::super::MemberKey::get(key.key.clone());
        let setter = super::super::MemberKey::set(key.key.clone());
        let mut classes: Vec<TypeId> = probe.hierarchy.name.keys().copied().collect();
        classes.sort();
        let mut named = FxHashMap::default();
        // Method declarations carry their symbol on the name child. The
        // declaration index also covers computed or otherwise unnamed nodes.
        let declarations: FxHashMap<NodeId, u32> = probe
            .snapshot
            .symbols
            .iter()
            .enumerate()
            .filter_map(|(at, symbol)| u32::try_from(at).ok().map(|at| (at, symbol)))
            .flat_map(|(at, symbol)| symbol.declarations.iter().map(move |node| (*node, at)))
            .collect();
        for ty in classes.iter().copied() {
            if probe.hierarchy.faces.contains(&ty) {
                continue;
            }
            let found = probe.hierarchy.ancestors(ty).find_map(|owner| {
                [&getter, &setter, &key]
                    .into_iter()
                    .find(|member| probe.hierarchy.declares_itself(owner, member))
                    .map(|member| (owner, member))
            });
            let Some((owner, selected)) = found else {
                continue;
            };
            self.by_class.insert(ty, None);
            if selected.accessor == MethodAccessor::Set {
                self.setter_only.insert(ty);
                continue;
            }
            let Some(name) = probe.hierarchy.name.get(&owner) else {
                continue;
            };
            let name = format!("{name}#{}", selected.emitted_name());
            let Some(declaration) = probe.member_declaration(owner, &selected.key) else {
                continue;
            };
            let declaration = probe.implementation_of(declaration);
            self.indirect_calls |= super::super::parameters::parameters_of(probe, declaration)
                .iter()
                .any(|&parameter| probe.default_of(parameter).is_some());
            let symbol = probe
                .name_node(declaration)
                .and_then(|name| probe.node(name).symbol.map(|symbol| symbol.0))
                .or_else(|| declarations.get(&declaration).copied());
            let Some(symbol) = symbol else {
                continue;
            };
            let index = *named.entry(name.clone()).or_insert_with(|| {
                let at = self.targets.len();
                self.targets.push(Target {
                    declaration,
                    symbol,
                    name,
                    getter: selected.accessor == MethodAccessor::Get,
                });
                at
            });
            self.by_class.insert(ty, Some(index));
        }
        if member == "toString" {
            self.collect_error_getters(probe, classes, &declarations, &mut named);
        }
    }

    pub(in crate::hir::lower) fn a_holder_declares(
        &self,
        hierarchy: &Hierarchy,
        ty: TypeId,
    ) -> bool {
        let interface = hierarchy.faces.contains(&ty);
        self.by_class
            .keys()
            .any(|&class| interface || hierarchy.descends(class, ty))
    }

    pub(in crate::hir::lower) fn class_target(&self, ty: TypeId) -> ClassTarget<'_> {
        if self.setter_only.contains(&ty) {
            return ClassTarget::SetterOnly;
        }
        match self.by_class.get(&ty) {
            None => ClassTarget::Default,
            Some(None) => ClassTarget::Unavailable,
            Some(Some(at)) => ClassTarget::Method(&self.targets[*at]),
        }
    }

    pub(super) fn error_getters(&self, ty: TypeId) -> [Option<usize>; 2] {
        self.error_getters.get(&ty).copied().unwrap_or_default()
    }

    pub(in crate::hir::lower) fn message_getter_classes(
        &self,
        hierarchy: &Hierarchy,
        base: TypeId,
    ) -> Vec<TypeId> {
        let mut classes: Vec<_> = self
            .error_getters
            .iter()
            .filter_map(|(&ty, getters)| {
                (getters[1].is_some() && hierarchy.descends(ty, base)).then_some(ty)
            })
            .collect();
        classes.sort_unstable_by_key(|ty| ty.0);
        self.error_message_owners
            .borrow_mut()
            .extend(classes.iter().copied());
        classes
    }

    pub(super) fn error_message_owners(&self) -> BTreeSet<TypeId> {
        self.error_message_owners.borrow().clone()
    }

    pub(in crate::hir::lower) fn record_error_message_owner(&self, ty: TypeId) {
        self.error_message_owners.borrow_mut().insert(ty);
    }

    pub(in crate::hir::lower) fn has_setter_only_descendant(
        &self,
        hierarchy: &Hierarchy,
        ty: TypeId,
    ) -> bool {
        self.setter_only
            .iter()
            .any(|&class| hierarchy.faces.contains(&ty) || hierarchy.descends(class, ty))
    }

    pub(in crate::hir::lower) fn potential_calls(
        &self,
        node: NodeId,
    ) -> impl Iterator<Item = Reached> {
        self.at(node)
            .iter()
            .map(|at| Reached::Printer(self.targets[*at].symbol))
    }

    pub(in crate::hir::lower) fn at(&self, node: NodeId) -> &[usize] {
        self.sites.get(&node).map_or(&[], Rc::as_ref)
    }

    fn for_value(
        &self,
        snapshot: &SemanticSnapshot,
        hierarchy: &Hierarchy,
        ty: &HirType,
    ) -> Rc<[usize]> {
        match ty {
            HirType::Erased => self.all.clone(),
            HirType::Managed(ManagedType::Object(ty))
                if ty.0 < crate::hir::SYNTHETIC_TYPE_FLOOR =>
            {
                self.for_type(snapshot, hierarchy, *ty)
            }
            HirType::Managed(ManagedType::Array(element)) => {
                self.for_value(snapshot, hierarchy, element)
            }
            _ => Rc::default(),
        }
    }

    /// Every printer: what an erased value may reach.
    pub(in crate::hir::lower) fn for_erased(&self) -> Rc<[usize]> {
        self.all.clone()
    }

    pub(in crate::hir::lower) fn for_conversion(
        &self,
        probe: &FuncBuilder<'_>,
        from: NodeId,
        ty: &HirType,
    ) -> Rc<[usize]> {
        let represented = self.for_value(probe.snapshot, probe.hierarchy, ty);
        let Some(source) = probe.snapshot.node_types.get(&from) else {
            return represented;
        };
        let source = self.for_type(probe.snapshot, probe.hierarchy, *source);
        if represented.is_empty() || source.len() == self.all.len() {
            return represented;
        }
        if source.is_empty() || represented.len() == self.all.len() {
            return source;
        }
        represented
            .iter()
            .filter(|at| source.binary_search(at).is_ok())
            .copied()
            .collect::<Vec<_>>()
            .into()
    }

    fn for_type(
        &self,
        snapshot: &SemanticSnapshot,
        hierarchy: &Hierarchy,
        ty: TypeId,
    ) -> Rc<[usize]> {
        if let Some(answer) = self.by_type.borrow().get(&ty) {
            return answer.clone();
        }
        let mut found = BTreeSet::new();
        let mut pending = vec![ty];
        let mut seen = BTreeSet::new();
        while let Some(at) = pending.pop() {
            if !seen.insert(at) {
                continue;
            }
            match snapshot.types.get(at.0 as usize).map(|record| &record.kind) {
                Some(TypeKind::Array(element)) => pending.push(*element),
                Some(TypeKind::Union(members) | TypeKind::Intersection(members)) => {
                    pending.extend(members);
                }
                Some(TypeKind::Object { .. })
                    if hierarchy.name.contains_key(&at) && !hierarchy.faces.contains(&at) =>
                {
                    found.extend(self.by_class.iter().filter_map(|(class, target)| {
                        hierarchy.descends(*class, at).then_some(*target).flatten()
                    }));
                    found.extend(
                        self.error_getters
                            .iter()
                            .filter_map(|(class, getters)| {
                                (hierarchy.descends(*class, at)
                                    && !self.by_class.contains_key(class))
                                .then_some(getters)
                            })
                            .flatten()
                            .flatten()
                            .copied(),
                    );
                }
                Some(TypeKind::TypeParameter {
                    constraint: Some(constraint),
                    ..
                }) => {
                    pending.push(*constraint);
                }
                Some(
                    TypeKind::Any
                    | TypeKind::Unknown
                    | TypeKind::Evolving
                    | TypeKind::Object { .. }
                    | TypeKind::TypeParameter {
                        constraint: None, ..
                    }
                    | TypeKind::Conditional { .. }
                    | TypeKind::IndexedAccess { .. }
                    | TypeKind::Structured
                    | TypeKind::Unsupported { .. },
                )
                | None => found.extend(self.all.iter().copied()),
                // A tuple refuses its printing representation, a function has
                // compiler-supplied text, and primitives run no program printer.
                Some(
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
                    | TypeKind::NonPrimitive
                    | TypeKind::Literal(_)
                    | TypeKind::Tuple(_)
                    | TypeKind::Function(_)
                    | TypeKind::KeyOf(_)
                    | TypeKind::TemplateLiteral { .. },
                ) => {}
            }
        }
        let answer: Rc<[usize]> = found.into_iter().collect::<Vec<_>>().into();
        self.by_type.borrow_mut().insert(ty, answer.clone());
        answer
    }
}

/// Only the existing language conversion points, not generic coercion,
/// inspection, property-key primitive formatting or future `ToPrimitive` work.
pub(in crate::hir::lower) fn conversion_inputs(
    probe: &FuncBuilder<'_>,
    node: NodeId,
) -> Vec<NodeId> {
    match probe.kind_of(node) {
        _ if probe.invocation(node).is_some() => {
            let Some(site) = probe.invocation(node) else {
                return Vec::new();
            };
            let callee = site.callee;
            let global = probe.builtin_global_reference(callee);
            let name = global.as_ref().map(|global| global.name.as_str());
            let builtin_string = name == Some("String")
                && probe
                    .snapshot
                    .call_targets
                    .get(&node)
                    .is_some_and(|target| target.callee.is_none());
            let error = name.is_some_and(crate::hir::builtin::is_error)
                && probe
                    .snapshot
                    .call_targets
                    .get(&node)
                    .is_some_and(|target| target.callee.is_none());
            let error_super = if probe.kind_of(callee) == Some(syntax::SUPER_KEYWORD) {
                probe
                    .enclosing_class(node)
                    .and_then(|class| super::super::instance_type_of(probe.snapshot, class))
                    .and_then(|ty| {
                        let named = probe
                            .hierarchy
                            .base
                            .get(&ty)
                            .and_then(|base| probe.hierarchy.constructor(*base))
                            .and_then(|base| probe.hierarchy.name.get(&base));
                        if named.is_none() {
                            probe.provided_error_base(ty)
                        } else {
                            None
                        }
                    })
            } else {
                None
            };
            if builtin_string || error || error_super.is_some() {
                let aggregate = name == Some("AggregateError")
                    || error_super.as_deref() == Some("AggregateError");
                return probe
                    .arguments_of(node)
                    .get(usize::from(aggregate))
                    .copied()
                    .into_iter()
                    .collect();
            }
            if let Some(receiver) = conversion_receiver(probe, callee) {
                return vec![receiver];
            }
            Vec::new()
        }
        Some(syntax::TEMPLATE_SPAN) => probe.children(node).first().copied().into_iter().collect(),
        Some(syntax::BINARY_EXPRESSION) => {
            let children = probe.children(node);
            let [left, operator, right] = children.as_slice() else {
                return Vec::new();
            };
            if matches!(
                probe.kind_of(*operator),
                Some(syntax::PLUS_TOKEN | syntax::PLUS_EQUALS_TOKEN)
            ) && [node, *left, *right]
                .into_iter()
                .any(|at| probe.type_of(at) == Some(HirType::Managed(ManagedType::String)))
            {
                return vec![*left, *right];
            }
            Vec::new()
        }
        _ => Vec::new(),
    }
}

fn conversion_receiver(probe: &FuncBuilder<'_>, callee: NodeId) -> Option<NodeId> {
    let children = probe.children(callee);
    let receiver = *children.first()?;
    let member = probe.called_member_name(*children.last()?)?;
    // Array join and toString convert the elements, and Error's builtin
    // toString reads the receiver's name and message.
    let converts = match member.as_str() {
        "join" => probe.receiver_is_an_array(callee),
        "toString" => {
            probe.receiver_is_an_array(callee)
                || matches!(probe.type_of(receiver), Some(HirType::Managed(ManagedType::Object(ty)))
                if probe.hierarchy.is_an_error(ty)
                    && probe.hierarchy.declaring(ty, &MemberKey::named("toString")).is_none())
        }
        _ => false,
    };
    converts.then_some(receiver)
}
