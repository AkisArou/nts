//! Declared identities grouped by the storage they share.

use rustc_hash::{FxHashMap, FxHashSet};

use super::{ClassIdentity, Layout, Program, TypeId};

/// A view over one immutable set of layouts and classes. Build it before
/// asking about individual allocations, descriptor tests, or printers.
#[derive(Debug, Default)]
pub struct ClassLayouts<'a> {
    by_layout: FxHashMap<&'a str, LayoutClasses<'a>>,
    empty: LayoutClasses<'a>,
}

impl<'a> ClassLayouts<'a> {
    #[must_use]
    pub fn new(program: &'a Program) -> Self {
        if program.classes.is_empty() {
            return Self::default();
        }
        let mut layouts_of_type: FxHashMap<TypeId, Vec<usize>> = FxHashMap::default();
        for (at, layout) in program.layouts.iter().enumerate() {
            for &ty in &layout.types {
                layouts_of_type.entry(ty).or_default().push(at);
            }
        }
        let mut by_layout = FxHashMap::<usize, Vec<&ClassIdentity>>::default();
        let mut seen = FxHashSet::default();
        for class in &program.classes {
            for at in class
                .types
                .iter()
                .flat_map(|ty| layouts_of_type.get(ty).into_iter().flatten().copied())
            {
                if seen.insert((at, class.symbol)) {
                    by_layout.entry(at).or_default().push(class);
                }
            }
        }
        Self {
            by_layout: by_layout
                .into_iter()
                .map(|(at, classes)| {
                    let layout = &program.layouts[at];
                    (
                        layout.name.as_str(),
                        LayoutClasses::new(program, layout, classes),
                    )
                })
                .collect(),
            empty: LayoutClasses::default(),
        }
    }

    /// The classes laid out as this shape, in declaration order.
    #[must_use]
    pub fn at(&self, layout: &Layout) -> &LayoutClasses<'a> {
        self.by_layout
            .get(layout.name.as_str())
            .unwrap_or(&self.empty)
    }
}

/// The declared classes of a shape and which types name them.
#[derive(Debug, Default)]
pub struct LayoutClasses<'a> {
    ordered: Vec<&'a ClassIdentity>,
    by_type: FxHashMap<TypeId, &'a ClassIdentity>,
    shared_names: FxHashSet<&'a str>,
    distinct: bool,
}

impl<'a> LayoutClasses<'a> {
    fn new(program: &Program, layout: &Layout, ordered: Vec<&'a ClassIdentity>) -> Self {
        let mut by_type = FxHashMap::default();
        let mut names = FxHashSet::default();
        let mut shared_names = FxHashSet::default();
        for &class in &ordered {
            for &ty in &class.types {
                by_type.entry(ty).or_insert(class);
            }
            if !names.insert(class.name.as_str()) {
                shared_names.insert(class.name.as_str());
            }
        }
        // A sole class needs a separate identity when another type uses its
        // shape, or a literal of the class's own type shares that shape.
        let distinct = ordered.len() > 1
            || layout
                .types
                .iter()
                .any(|ty| !by_type.contains_key(ty) || program.plain_records.contains(ty));
        Self {
            ordered,
            by_type,
            shared_names,
            distinct,
        }
    }

    #[must_use]
    pub fn declared(&self) -> &[&'a ClassIdentity] {
        &self.ordered
    }

    #[must_use]
    pub fn declared_for(&self, ty: TypeId) -> Option<&'a ClassIdentity> {
        self.by_type.get(&ty).copied()
    }

    /// Classes with their own runtime identity, in declaration order. The
    /// layout's identity suffices for its sole class when it has no other
    /// users. The JVM also uses `declared` when the shape is an interface.
    #[must_use]
    pub fn distinct(&self) -> &[&'a ClassIdentity] {
        if self.distinct { &self.ordered } else { &[] }
    }

    #[must_use]
    pub fn distinct_for(&self, ty: TypeId) -> Option<&'a ClassIdentity> {
        self.distinct.then(|| self.declared_for(ty)).flatten()
    }

    /// Whether the emitted operations use the layout's own identity.
    #[must_use]
    pub fn uses_layout_identity(&self, layout: &Layout, used: &FxHashSet<TypeId>) -> bool {
        self.distinct().is_empty()
            || layout
                .types
                .iter()
                .any(|ty| used.contains(ty) && self.distinct_for(*ty).is_none())
    }

    #[must_use]
    pub fn shares_name(&self, class: &ClassIdentity) -> bool {
        self.shared_names.contains(class.name.as_str())
    }
}
