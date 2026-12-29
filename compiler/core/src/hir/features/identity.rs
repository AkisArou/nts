//! Library-global identity, independently of which provider is selected.
//!
//! Scope membership and provenance come from the checker-owned symbol record.
//! A written name, a type with that name, or a module export is not that fact.

use nts_semantic_schema::{
    DeclarationSource, Library, SemanticSnapshot, SnapshotError, SymbolFlags, SymbolId,
    SymbolRecord,
};

/// The global names an attribution answers for as library features.
///
/// A walk that wants only some features asks about only their names. Another
/// name still resolves, since an owner or a constructor relation runs through
/// it, but an invalid global identity of it is not the walk's to report: a
/// program that re-declares an unasked builtin with its own type compiles as it
/// would without the walk, and lowering refuses a use of that declaration by
/// name, as [`global_binding`] tells it to. An asked name's error stands.
#[derive(Debug, Clone, Copy)]
pub enum AskedNames<'a> {
    /// Every global name.
    Every,
    /// These names, and no other.
    Only(&'a std::collections::BTreeSet<&'a str>),
}

impl AskedNames<'_> {
    fn asks(self, record: &SymbolRecord) -> bool {
        match self {
            Self::Every => true,
            Self::Only(names) => record
                .name
                .public_name()
                .is_some_and(|name| names.contains(name)),
        }
    }
}

/// The two independent meanings in the checker's global binding tables.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GlobalMeaning {
    Value,
    Type,
}

/// A checked binding in one snapshot. It borrows that snapshot and cannot be
/// retained as the identity of a later checking revision.
#[derive(Debug, Clone, Copy)]
pub struct GlobalBinding<'a> {
    symbol: SymbolId,
    record: &'a SymbolRecord,
    name: &'a str,
    library: &'a Library,
    meaning: GlobalMeaning,
}

impl<'a> GlobalBinding<'a> {
    #[must_use]
    pub const fn symbol(self) -> SymbolId {
        self.symbol
    }
    #[must_use]
    pub const fn record(self) -> &'a SymbolRecord {
        self.record
    }
    #[must_use]
    pub const fn name(self) -> &'a str {
        self.name
    }
    #[must_use]
    pub const fn library(self) -> &'a Library {
        self.library
    }
    #[must_use]
    pub const fn meaning(self) -> GlobalMeaning {
        self.meaning
    }

    /// Source-level membership only. Target/helper and call-shape eligibility
    /// remain separate resolver/lowering obligations.
    #[must_use]
    pub fn compiler_provided(self) -> bool {
        super::compiler::provides_binding(self.library, self.name)
    }
}

/// Follow checked aliases, then require the exact global meaning and the
/// declaration-library fact. Emitting source value declarations shadow library
/// globals; type augmentations and compatible ambient declarations do not.
///
/// Invalid identities and alias cycles are errors, not an absent requirement.
pub fn global_binding(
    symbols: &[SymbolRecord],
    mut symbol: SymbolId,
    meaning: GlobalMeaning,
) -> Result<Option<GlobalBinding<'_>>, SnapshotError> {
    // A non-cyclic chain visits at most the number of symbols in the arena.
    // This bounds malformed inputs without recursion or a per-lookup hash set.
    for _ in 0..symbols.len() {
        let record = symbols.get(symbol.0 as usize).ok_or_else(|| {
            SnapshotError::Project("global binding refers to an unknown symbol".into())
        })?;
        if let Some(target) = record.aliased {
            symbol = target;
            continue;
        }
        let value = if meaning == GlobalMeaning::Value {
            record.checked_value_provenance()?
        } else {
            None
        };
        if let Some(ambient) = value.and_then(|value| value.ambient_global) {
            let global = symbols.get(ambient.symbol.0 as usize).ok_or_else(|| {
                SnapshotError::Project(format!(
                    "invalid ambient global identity for `{}`",
                    record.name
                ))
            })?;
            global.checked_value_provenance()?;
            if !global.flags.contains(SymbolFlags::GLOBAL_VALUE) || global.name != record.name {
                return Err(SnapshotError::Project(format!(
                    "invalid ambient global identity for `{}`",
                    record.name
                )));
            }
            if global.value_library().is_none() {
                return Ok(None);
            }
            if !ambient.identical_type {
                return Err(SnapshotError::Project(format!(
                    "an ambient re-declaration of builtin `{}` with a different type",
                    global.name
                )));
            }
            symbol = ambient.symbol;
            continue;
        }
        let flag = match meaning {
            GlobalMeaning::Value => SymbolFlags::GLOBAL_VALUE,
            GlobalMeaning::Type => SymbolFlags::GLOBAL_TYPE,
        };
        if !record.flags.contains(flag) {
            return Ok(None);
        }
        let library = match meaning {
            GlobalMeaning::Value => record.value_library(),
            GlobalMeaning::Type => record.library.as_ref(),
        };
        let Some(library) = library else {
            return Ok(None);
        };
        if (meaning == GlobalMeaning::Type && !record.declarations.is_empty())
            || record.declaration_sites.is_empty()
        {
            return Err(SnapshotError::Project(format!(
                "library global `{}` has contradictory declaration provenance",
                record.name
            )));
        }
        let name = record.name.public_name().ok_or_else(|| {
            SnapshotError::Project("a library global has no public binding name".into())
        })?;
        return Ok(Some(GlobalBinding {
            symbol,
            record,
            name,
            library,
            meaning,
        }));
    }
    Err(SnapshotError::Project("cyclic global binding alias".into()))
}

/// The feature supplying this checked reference. Owners are followed only
/// through library-owned symbols, so a source member keeps its own attribution.
pub fn feature_binding(
    snapshot: &SemanticSnapshot,
    symbol: SymbolId,
    meaning: GlobalMeaning,
) -> Result<Option<FeatureBinding<'_>>, SnapshotError> {
    FeatureBindings::new(snapshot).get(symbol, meaning)
}

/// A checked declaration and the feature it supplies. A library instance
/// interface can supply a runtime feature without declaring its global value.
#[derive(Debug, Clone, Copy)]
pub struct FeatureBinding<'a> {
    symbol: SymbolId,
    record: &'a SymbolRecord,
    name: &'a str,
    library: &'a Library,
}

impl<'a> FeatureBinding<'a> {
    #[must_use]
    pub const fn symbol(self) -> SymbolId {
        self.symbol
    }
    #[must_use]
    pub const fn record(self) -> &'a SymbolRecord {
        self.record
    }
    #[must_use]
    pub const fn name(self) -> &'a str {
        self.name
    }
    #[must_use]
    pub const fn library(self) -> &'a Library {
        self.library
    }
}

impl<'a> From<GlobalBinding<'a>> for FeatureBinding<'a> {
    fn from(binding: GlobalBinding<'a>) -> Self {
        Self {
            symbol: binding.symbol,
            record: binding.record,
            name: binding.name,
            library: binding.library,
        }
    }
}

// Checked ES global interfaces that supply instance members of a different
// runtime feature. Direct references to these interfaces remain type bindings.
const ES_INSTANCE_FACETS: &[(&str, &str)] = &[
    ("CallableFunction", "Function"),
    ("NewableFunction", "Function"),
    ("ReadonlyArray", "Array"),
    ("ReadonlyMap", "Map"),
    ("ReadonlySet", "Set"),
];

#[derive(Debug, Clone, Copy)]
enum Identity {
    Global(SymbolId, GlobalMeaning),
    EsFacet(SymbolId, &'static str),
}

type Answer = Result<Option<Identity>, std::sync::Arc<str>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Projection {
    Reference,
    // A merged owner can have members declared by more than one library.
    Owner { es_member: bool },
    Global,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Key {
    symbol: SymbolId,
    meaning: GlobalMeaning,
    projection: Projection,
}

enum Step<'a> {
    Done(Option<Identity>),
    Next(Key, Check<'a>),
}
enum Check<'a> {
    Alias,
    Owner(&'a Library),
    Constructor(&'a Library),
}

/// Counts at the actual attribution dependency transitions, excluding hits.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AttributionWork {
    pub owner_hops: usize,
    pub alias_hops: usize,
    pub constructor_hops: usize,
}

/// One run's canonical attribution cache, borrowing its immutable checked
/// symbol arena. Every reference/owner/global projection, including negative
/// and cycle/error answers, is resolved once by an iterative dependency walk.
#[derive(Debug)]
pub struct FeatureBindings<'a> {
    symbols: &'a [SymbolRecord],
    declaration_sources: &'a [DeclarationSource],
    asked: AskedNames<'a>,
    answers: rustc_hash::FxHashMap<Key, Answer>,
    work: AttributionWork,
}

impl<'a> FeatureBindings<'a> {
    #[must_use]
    pub fn new(snapshot: &'a SemanticSnapshot) -> Self {
        Self::asking(snapshot, AskedNames::Every)
    }
    /// An attribution that looks up only `asked` as library globals.
    #[must_use]
    pub fn asking(snapshot: &'a SemanticSnapshot, asked: AskedNames<'a>) -> Self {
        Self {
            symbols: &snapshot.symbols,
            declaration_sources: &snapshot.declaration_sources,
            asked,
            answers: rustc_hash::FxHashMap::default(),
            work: AttributionWork::default(),
        }
    }
    #[must_use]
    pub const fn work(&self) -> AttributionWork {
        self.work
    }
    pub fn get(
        &mut self,
        symbol: SymbolId,
        meaning: GlobalMeaning,
    ) -> Result<Option<FeatureBinding<'a>>, SnapshotError> {
        match self.identity(Key {
            symbol,
            meaning,
            projection: Projection::Reference,
        })? {
            Some(Identity::Global(symbol, meaning)) => {
                Ok(global_binding(self.symbols, symbol, meaning)?.map(FeatureBinding::from))
            }
            Some(Identity::EsFacet(symbol, name)) => Ok(Some(FeatureBinding {
                symbol,
                record: &self.symbols[symbol.0 as usize],
                name,
                library: &Library::Es,
            })),
            None => Ok(None),
        }
    }
    pub fn global(
        &mut self,
        symbol: SymbolId,
        meaning: GlobalMeaning,
    ) -> Result<Option<GlobalBinding<'a>>, SnapshotError> {
        match self.identity(Key {
            symbol,
            meaning,
            projection: Projection::Global,
        })? {
            Some(Identity::Global(symbol, meaning)) => {
                global_binding(self.symbols, symbol, meaning)
            }
            Some(Identity::EsFacet(..)) => Err(SnapshotError::Project(
                "global lookup reached a library instance facet".into(),
            )),
            None => Ok(None),
        }
    }
    fn identity(&mut self, key: Key) -> Result<Option<Identity>, SnapshotError> {
        self.resolve(key)
            .map_err(|error| SnapshotError::Project(error.to_string()))
    }
    fn resolve(&mut self, root: Key) -> Answer {
        let mut path = Vec::new();
        let mut active = rustc_hash::FxHashSet::default();
        let mut at = root;
        let mut answer = loop {
            if let Some(answer) = self.answers.get(&at) {
                break answer.clone();
            }
            if !active.insert(at) {
                break Err("cyclic feature owner or alias".into());
            }
            match self.step(at) {
                Ok(Step::Done(answer)) => {
                    self.answers.insert(at, Ok(answer));
                    break Ok(answer);
                }
                Ok(Step::Next(next, check)) => {
                    path.push((at, check));
                    at = next;
                }
                Err(error) => {
                    self.answers.insert(at, Err(error.clone()));
                    break Err(error);
                }
            }
        };
        while let Some((key, check)) = path.pop() {
            answer = self.check(answer, check);
            self.answers.insert(key, answer.clone());
        }
        answer
    }
    fn step(&mut self, key: Key) -> Result<Step<'a>, std::sync::Arc<str>> {
        let record = self
            .symbols
            .get(key.symbol.0 as usize)
            .ok_or("feature binding refers to an unknown symbol")?;
        if let Some(alias) = record.aliased {
            self.work.alias_hops += 1;
            return Ok(Step::Next(
                Key {
                    symbol: alias,
                    ..key
                },
                Check::Alias,
            ));
        }
        let global = match global_binding(self.symbols, key.symbol, key.meaning) {
            Ok(global) => global,
            // A name the walk does not ask about is none of its features, so
            // a conflicting re-declaration of it is not this walk's to judge.
            Err(_) if !self.asked.asks(record) => None,
            Err(error) => return Err(failure(error)),
        };
        if global.is_some() {
            return Ok(Step::Done(Some(Identity::Global(key.symbol, key.meaning))));
        }
        if key.projection == Projection::Global {
            return Ok(Step::Done(None));
        }
        if matches!(key.projection, Projection::Owner { es_member: true })
            && key.meaning == GlobalMeaning::Value
            && let Some(runtime) = self.es_instance_facet(key.symbol, record)?
        {
            return Ok(Step::Done(Some(Identity::EsFacet(key.symbol, runtime))));
        }
        let Some(library) = record.library.as_ref() else {
            return Ok(Step::Done(None));
        };
        if !record.declarations.is_empty() || record.declaration_sites.is_empty() {
            return Err("contradictory library member ownership".into());
        }
        if matches!(key.projection, Projection::Owner { .. })
            && let Some(value) = record.constructor_value
        {
            self.work.constructor_hops += 1;
            return Ok(Step::Next(
                Key {
                    symbol: value,
                    meaning: GlobalMeaning::Value,
                    projection: Projection::Global,
                },
                Check::Constructor(library),
            ));
        }
        let Some(owner) = record.owner else {
            return Ok(Step::Done(None));
        };
        self.work.owner_hops += 1;
        if self
            .symbols
            .get(owner.0 as usize)
            .and_then(|owner| owner.library.as_ref())
            .is_some_and(|owner| owner != library)
        {
            return Err("contradictory library member ownership".into());
        }
        Ok(Step::Next(
            Key {
                symbol: owner,
                projection: Projection::Owner {
                    es_member: *library == Library::Es,
                },
                ..key
            },
            Check::Owner(library),
        ))
    }

    fn es_instance_facet(
        &self,
        symbol: SymbolId,
        record: &SymbolRecord,
    ) -> Result<Option<&'static str>, std::sync::Arc<str>> {
        if !record
            .flags
            .contains(SymbolFlags::GLOBAL_TYPE.union(SymbolFlags::INTERFACE))
        {
            return Ok(None);
        }
        let Some(&(_, runtime)) = ES_INSTANCE_FACETS
            .iter()
            .find(|&&(facet, _)| record.name.public_name() == Some(facet))
        else {
            return Ok(None);
        };
        if let Some(binding) =
            global_binding(self.symbols, symbol, GlobalMeaning::Type).map_err(failure)?
        {
            return Ok((*binding.library() == Library::Es).then_some(runtime));
        }
        // A source augmentation makes the merged symbol's library field
        // empty. Its checked ES declaration still supplies ES-owned members.
        let has_es_declaration = !record.declarations.is_empty()
            && record.declaration_sites.iter().any(|site| {
                self.declaration_sources
                    .get(site.source.0 as usize)
                    .is_some_and(|source| {
                        Library::of_path(source.path.as_str()) == Some(Library::Es)
                    })
            });
        Ok(has_es_declaration.then_some(runtime))
    }

    /// A resolved global's library as [`global_binding`] reads it for that
    /// meaning: a value's from its value declarations, a type's from its
    /// symbol. A target's surface may declare a lib's interface in the
    /// program's files (`target.chromium()`'s `HTMLButtonElement`) while its
    /// value stays the library's; the value binding is still the library's.
    fn library_of(&self, identity: Identity) -> Option<&'a Library> {
        let Identity::Global(symbol, meaning) = identity else {
            return Some(&Library::Es);
        };
        let record = self.symbols.get(symbol.0 as usize)?;
        match meaning {
            GlobalMeaning::Value => record.value_library(),
            GlobalMeaning::Type => record.library.as_ref(),
        }
    }

    fn check(&self, answer: Answer, check: Check<'a>) -> Answer {
        let answer = answer?;
        match (answer, check) {
            (answer, Check::Alias) => Ok(answer),
            (None, Check::Owner(_)) => Ok(None),
            (Some(identity), Check::Owner(library) | Check::Constructor(library))
                if self.library_of(identity) == Some(library) =>
            {
                Ok(Some(identity))
            }
            _ => Err("invalid library owner or constructor value relation".into()),
        }
    }
}

fn failure(error: SnapshotError) -> std::sync::Arc<str> {
    match error {
        SnapshotError::Project(message) => message.into(),
        error => error.to_string().into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_es_instance_facet_names_a_manifest_feature() {
        let manifest = super::super::compiler_providers();
        for &(facet, runtime) in ES_INSTANCE_FACETS {
            assert!(
                manifest
                    .iter()
                    .any(|provider| { provider.feature.strip_prefix("es:") == Some(runtime) }),
                "{facet} points to a missing provider feature {runtime}"
            );
        }
    }
}
