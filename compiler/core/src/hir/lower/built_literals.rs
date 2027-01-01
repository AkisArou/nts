//! Which object literals of the program make an object of a type.
//!
//! Whether a type's keys can be listed depends on the literals that build it,
//! and a program lists many types: the literals are found by their type, in an
//! index the first question builds, and not by asking each of them again.

use rustc_hash::{FxHashMap, FxHashSet};

use super::{FuncBuilder, HirType, Layout, ManagedType, NodeId, TypeId, TypeKind, syntax};

/// Object literals by what they make.
#[derive(Debug, Clone, Default)]
pub(super) struct BuiltLiterals {
    /// By each type a literal is built at: its context's, and its own.
    at: FxHashMap<TypeId, Vec<NodeId>>,
    /// By the names of its own type's properties, sorted.
    named: FxHashMap<Vec<String>, Vec<NodeId>>,
    /// Those written in a generic declaration, each copy of which builds them
    /// at types of its own.
    in_generics: Vec<NodeId>,
    /// Those of `in_generics` that are written for a type other than their own,
    /// which only a copy may know.
    for_another_type: Vec<NodeId>,
}

impl BuiltLiterals {
    /// The index of `literals`, for `asker`'s program.
    fn of(asker: &FuncBuilder, literals: &[NodeId]) -> Self {
        let program = asker.in_no_copy();
        let generics: FxHashSet<NodeId> = if literals.is_empty() {
            FxHashSet::default()
        } else {
            generic_declarations(&program)
        };
        let mut index = Self::default();
        for &literal in literals {
            for ty in program.built_in_any_copy(literal) {
                index.at.entry(ty).or_default().push(literal);
            }
            if let Some(names) = program.own_names(literal) {
                index.named.entry(names).or_default().push(literal);
            }
            if !generics.is_empty()
                && std::iter::successors(program.syntactic_parent(literal), |at| {
                    program.syntactic_parent(*at)
                })
                .any(|at| generics.contains(&at))
            {
                index.in_generics.push(literal);
                let own = program.snapshot.node_types.get(&literal);
                if program
                    .destinations(literal, 0)
                    .iter()
                    .any(|ty| Some(ty) != own)
                {
                    index.for_another_type.push(literal);
                }
            }
        }
        index
    }

    /// The literals built at `owner` itself, in source order.
    fn built_as(&self, asker: &FuncBuilder, owner: TypeId) -> Vec<NodeId> {
        let mut found = self.at.get(&owner).cloned().unwrap_or_default();
        if !(asker.substitution.is_empty() && asker.sources.is_empty()) {
            found.extend(
                self.in_generics
                    .iter()
                    .copied()
                    .filter(|literal| asker.built_at(*literal).any(|ty| ty == owner)),
            );
            found.sort_unstable();
            found.dedup();
        }
        found
    }

    /// The literals that make an object laid out as `owner`, in source order.
    fn laid_out_as(&self, asker: &FuncBuilder, owner: TypeId, layout: &Layout) -> Vec<NodeId> {
        let mut found: Vec<NodeId> = std::iter::once(&owner)
            .chain(&layout.types)
            .filter_map(|ty| self.at.get(ty))
            .flatten()
            .copied()
            .collect();
        if !(asker.substitution.is_empty() && asker.sources.is_empty()) {
            found.extend(self.in_generics.iter().copied().filter(|literal| {
                asker
                    .built_at(*literal)
                    .any(|ty| ty == owner || layout.types.contains(&ty))
            }));
        }
        found.sort_unstable();
        found.dedup();
        found
    }
}

/// The literals of one kind, with their index once something asks for it.
#[derive(Debug, Clone, Default)]
pub(super) struct Literals {
    pub(super) all: Vec<NodeId>,
    built: std::cell::OnceCell<BuiltLiterals>,
}

impl From<Vec<NodeId>> for Literals {
    fn from(all: Vec<NodeId>) -> Self {
        Self {
            all,
            built: std::cell::OnceCell::new(),
        }
    }
}

impl Literals {
    /// Those that make an object laid out as `owner`, in source order.
    pub(super) fn laid_out_as(
        &self,
        asker: &FuncBuilder,
        owner: TypeId,
        layout: &Layout,
    ) -> Vec<NodeId> {
        self.built(asker).laid_out_as(asker, owner, layout)
    }

    /// Those whose own type has the names `listed`: one layout may hold it and
    /// a type of those names written elsewhere.
    pub(super) fn named_alike(&self, asker: &FuncBuilder, listed: &[String]) -> &[NodeId] {
        let mut names = listed.to_vec();
        names.sort_unstable();
        self.built(asker)
            .named
            .get(&names)
            .map_or(&[], Vec::as_slice)
    }

    /// Those built at the type `owner`, in source order, without asking where
    /// it is laid out.
    pub(super) fn built_as(&self, asker: &FuncBuilder, owner: TypeId) -> Vec<NodeId> {
        self.built(asker).built_as(asker, owner)
    }

    /// Those written in a generic declaration for a type other than their own:
    /// a copy may build one where no question finds it.
    pub(super) fn for_another_type_in_generics(&self, asker: &FuncBuilder) -> &[NodeId] {
        &self.built(asker).for_another_type
    }

    fn built(&self, asker: &FuncBuilder) -> &BuiltLiterals {
        self.built
            .get_or_init(|| BuiltLiterals::of(asker, &self.all))
    }
}

/// The functions, classes and types that declare a type parameter.
fn generic_declarations(program: &FuncBuilder) -> FxHashSet<NodeId> {
    (0..program.snapshot.nodes.len())
        .filter_map(|at| u32::try_from(at).ok().map(NodeId))
        .filter(|at| program.kind_of(*at) == Some(syntax::TYPE_PARAMETER))
        .filter_map(|parameter| program.syntactic_parent(parameter))
        .collect()
}

impl<'a> FuncBuilder<'a> {
    /// A builder that asks of the same program, and is no copy of a generic:
    /// what it answers of a type parameter holds for the whole program.
    pub(super) fn in_no_copy(&self) -> FuncBuilder<'a> {
        FuncBuilder::within(
            self.snapshot,
            self.foreign,
            self.module,
            self.hierarchy,
            self.closures.clone(),
        )
    }

    /// The types the object `literal` makes may be built at: its context's and
    /// its own.
    pub(super) fn built_at(&self, literal: NodeId) -> impl Iterator<Item = TypeId> {
        let object = |ty: Option<HirType>| match ty {
            Some(HirType::Managed(ManagedType::Object(ty))) => Some(ty),
            _ => None,
        };
        let rest = self.object_rest_target(literal);
        let context = if rest.is_some() {
            None
        } else {
            self.contextual_union_member(literal)
                .or_else(|| object(self.contextual_type(literal, 0)))
                .or_else(|| match self.destinations(literal, 0).as_slice() {
                    &[ty] => object(self.represent(ty)),
                    _ => None,
                })
        };
        let expression = rest.unwrap_or(literal);
        let own = object(self.type_of(expression))
            .or_else(|| self.snapshot.node_types.get(&expression).copied());
        context
            .into_iter()
            .chain(own.filter(|own| context != Some(*own)))
    }

    /// [`Self::built_at`] in each copy of the generic `literal` is written in.
    fn built_in_any_copy(&self, literal: NodeId) -> impl Iterator<Item = TypeId> {
        self.built_at(literal)
            .flat_map(|ty| self.hierarchy.made_at(ty))
    }

    /// The names of the properties of `literal`'s own type, sorted, where all
    /// of them are public.
    pub(super) fn own_names(&self, literal: NodeId) -> Option<Vec<String>> {
        let literal = self.object_rest_target(literal).unwrap_or(literal);
        let ty = self.snapshot.node_types.get(&literal)?;
        let TypeKind::Object { properties } = &self.snapshot.types.get(ty.0 as usize)?.kind else {
            return None;
        };
        let mut names = properties
            .iter()
            .map(|property| property.name.public_name().map(str::to_owned))
            .collect::<Option<Vec<String>>>()?;
        names.sort_unstable();
        Some(names)
    }
}
