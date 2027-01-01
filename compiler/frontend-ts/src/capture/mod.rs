//! Build one owned semantic graph from the requested native program.
//!
//! Every file's syntax identity is associated before any declaration is
//! resolved. A cross-file declaration is therefore an ordinary lookup; no
//! declaration handle or deferred transport repair survives this boundary.

mod declarations;
mod diagnostics;
mod graph;
mod member_demands;
mod queries;
mod signatures;
mod symbols;
mod types;

pub(crate) use diagnostics::append as append_diagnostics;

#[cfg(test)]
mod tests;

use camino::{Utf8Path, Utf8PathBuf};
use nts_diagnostics::{SourceFile, SourceId};
use nts_frontend_tsrs::{File, Node, Signature, Symbol, Type};
use nts_semantic_schema::{
    ModuleRecord, NodeId, SCHEMA_VERSION, SemanticSnapshot, SignatureId, SnapshotError, SymbolId,
    TypeId,
};
use rustc_hash::{FxHashMap, FxHashSet};

/// Native identities are lookup keys only. Arena and worklist insertion order
/// comes from native source/visitor order, never a checker ID or hash iteration.
pub(crate) struct Capture<'p, 'r> {
    snapshot: SemanticSnapshot,
    first_node: usize,
    first_module: usize,
    first_type: usize,
    project_root: &'r Utf8Path,
    /// One identity map per role, indexed by `PathRole as usize`.
    workspace_uris: [FxHashMap<Utf8PathBuf, String>; 2],
    #[cfg(test)]
    workspace_uri_resolutions: usize,
    nodes: FxHashMap<Node<'p>, NodeId>,
    native_nodes: Vec<Option<Node<'p>>>,
    declaration_source_ids: FxHashMap<Node<'p>, nts_semantic_schema::DeclarationSourceId>,
    queries: Vec<queries::Queries>,
    files: Vec<(File<'p>, NodeId)>,
    symbols: FxHashMap<Symbol<'p>, SymbolId>,
    symbol_work: Vec<Symbol<'p>>,
    symbol_edges: usize,
    constructor_owners: FxHashSet<Symbol<'p>>,
    types: FxHashMap<Type<'p>, TypeId>,
    type_work: Vec<Type<'p>>,
    reused_well_known: FxHashSet<nts_semantic_schema::WellKnownSymbol>,
    signatures: FxHashMap<(Signature<'p>, bool), SignatureId>,
    type_budget_exhausted: bool,
    /// The library namespaces the captured files supply
    /// ([`crate::planning::BundledProject::namespaces`]).
    supplied: Option<&'r std::collections::BTreeSet<String>>,
    #[cfg(test)]
    type_query_trace: Vec<graph::TypeQuery>,
}

impl<'p, 'r> Capture<'p, 'r> {
    /// Files have already passed nts's source/library/surface inclusion policy.
    /// Only the requested Project's files may be passed here; referenced
    /// programs are not merged into a compilation's identity domain.
    pub(crate) fn syntax(
        project_root: &'r Utf8Path,
        files: impl IntoIterator<Item = File<'p>>,
        semantics: nts_frontend_tsrs::ProjectSemantics,
    ) -> Result<Self, SnapshotError> {
        let roots: FxHashSet<&Utf8Path> = semantics.root_files.iter().map(AsRef::as_ref).collect();
        let snapshot = SemanticSnapshot {
            schema_version: SCHEMA_VERSION,
            semantics: nts_semantic_schema::ProjectSemantics {
                use_define_for_class_fields: semantics.use_define_for_class_fields,
                experimental_decorators: semantics.experimental_decorators,
                emit_decorator_metadata: semantics.emit_decorator_metadata,
                verbatim_module_syntax: semantics.verbatim_module_syntax,
                preserve_const_enums: semantics.preserve_const_enums,
                isolated_modules: semantics.isolated_modules,
                strict: semantics.strict,
                strict_null_checks: semantics.strict_null_checks,
                no_implicit_any: semantics.no_implicit_any,
                strict_function_types: semantics.strict_function_types,
                strict_bind_call_apply: semantics.strict_bind_call_apply,
                strict_property_initialization: semantics.strict_property_initialization,
                strict_builtin_iterator_return: semantics.strict_builtin_iterator_return,
                no_implicit_this: semantics.no_implicit_this,
                use_unknown_in_catch_variables: semantics.use_unknown_in_catch_variables,
                always_strict: semantics.always_strict,
                no_unchecked_indexed_access: semantics.no_unchecked_indexed_access,
                exact_optional_property_types: semantics.exact_optional_property_types,
                disabled_strict_sources: strict_option_sources(
                    project_root,
                    semantics.disabled_strict_sources,
                )?,
            },
            ..SemanticSnapshot::default()
        };
        Self::extend(project_root, files, &roots, snapshot)
    }

    pub(crate) fn extend(
        project_root: &'r Utf8Path,
        files: impl IntoIterator<Item = File<'p>>,
        roots: &FxHashSet<&Utf8Path>,
        snapshot: SemanticSnapshot,
    ) -> Result<Self, SnapshotError> {
        let mut capture = Self {
            first_node: snapshot.nodes.len(),
            first_module: snapshot.modules.len(),
            first_type: snapshot.types.len(),
            snapshot,
            project_root,
            workspace_uris: Default::default(),
            #[cfg(test)]
            workspace_uri_resolutions: 0,
            nodes: FxHashMap::default(),
            native_nodes: Vec::new(),
            declaration_source_ids: FxHashMap::default(),
            queries: Vec::new(),
            files: Vec::new(),
            symbols: FxHashMap::default(),
            symbol_work: Vec::new(),
            symbol_edges: 0,
            constructor_owners: FxHashSet::default(),
            types: FxHashMap::default(),
            type_work: Vec::new(),
            reused_well_known: FxHashSet::default(),
            signatures: FxHashMap::default(),
            type_budget_exhausted: false,
            supplied: None,
            #[cfg(test)]
            type_query_trace: Vec::new(),
        };
        let previously_captured = if capture.first_module == 0 {
            FxHashMap::default()
        } else {
            capture
                .snapshot
                .modules
                .iter()
                .filter_map(|module| {
                    let source = &capture.snapshot.sources[module.file.0 as usize];
                    source
                        .bundled
                        .as_ref()
                        .map(|_| (source.display_path.clone(), module.root))
                })
                .collect()
        };
        for file in files {
            capture.add_file(file, roots, previously_captured.get(file.path()).copied())?;
        }
        capture.queries =
            queries::for_nodes(&capture.snapshot, capture.first_node, &capture.native_nodes);
        Ok(capture)
    }

    /// These files supply the library's `namespaces`, so the members of the
    /// namespaces' records are captured with them.
    pub(crate) fn supplying(mut self, namespaces: &'r std::collections::BTreeSet<String>) -> Self {
        self.supplied = (!namespaces.is_empty()).then_some(namespaces);
        self
    }

    fn add_file(
        &mut self,
        file: File<'p>,
        roots: &FxHashSet<&Utf8Path>,
        previous: Option<NodeId>,
    ) -> Result<(), SnapshotError> {
        let source = SourceId(arena_index(self.snapshot.sources.len())?);
        let tree = crate::native_ast::capture(file, source)?;
        if let Some(previous) = previous {
            return self.remap_bundled_file(file, previous, tree);
        }
        let context = self.intern_declaration_source(file, Some(&tree.tree))?;
        self.snapshot.source_contexts.insert(source, context);
        if file.is_unchecked_javascript() {
            self.snapshot.unchecked_javascript.insert(source);
        }
        let base = arena_index(self.snapshot.nodes.len())?;
        self.snapshot
            .nodes
            .extend(tree.tree.nodes.into_iter().map(|mut node| {
                node.parent = node.parent.map(|id| NodeId(id.0 + base));
                for child in &mut node.children {
                    child.0 += base;
                }
                node
            }));
        self.snapshot.diagnostics.extend(tree.tree.diagnostics);
        self.native_nodes.extend(tree.native_nodes);
        for (native, local) in tree.by_node {
            self.nodes.insert(native, NodeId(local.0 + base));
        }
        let uri = self.workspace_uri(file.path(), PathRole::File)?;
        self.snapshot.sources.push(SourceFile {
            uri,
            display_path: file.path().to_owned(),
            digest: tree.tree.digest,
            rewritten_by: None,
            rewritten_map: Vec::new(),
            root: roots.contains(file.path()),
            bundled: None,
        });
        self.files.push((file, NodeId(base)));
        self.snapshot.modules.push(ModuleRecord {
            file: source,
            root: NodeId(base),
            imports: Vec::new(),
            exports: Vec::new(),
        });
        Ok(())
    }

    /// A later dependency can import a shared file already captured by an
    /// earlier provider project. Its native nodes have new keys. Reattach
    /// their declarations to the existing owned syntax without querying
    /// their graph again or adding another module to evaluate.
    fn remap_bundled_file(
        &mut self,
        file: File<'p>,
        root: NodeId,
        tree: crate::native_ast::Captured<'p>,
    ) -> Result<(), SnapshotError> {
        let source_id = self.snapshot.nodes[root.0 as usize].origin.location.file;
        let context = self.snapshot.source_contexts[&source_id];
        let source = &self.snapshot.declaration_sources[context.0 as usize];
        if source.project != file.project_config_path()
            || source.digest != tree.tree.digest
            || source.utf16_len != tree.tree.nodes[0].origin.location.span.end
        {
            return Err(SnapshotError::Project(format!(
                "a later provider loaded {} with a different declaration context",
                file.path()
            )));
        }
        self.declaration_source_ids.insert(file.root(), context);
        for (native, local) in tree.by_node {
            self.nodes.insert(native, NodeId(root.0 + local.0));
        }
        Ok(())
    }

    fn native_node(&self, id: NodeId) -> Option<Node<'p>> {
        self.native_nodes
            .get((id.0 as usize).checked_sub(self.first_node)?)
            .copied()
            .flatten()
    }

    fn workspace_uri(&mut self, path: &Utf8Path, role: PathRole) -> Result<String, SnapshotError> {
        if let Some(uri) = self.workspace_uris[role as usize].get(path) {
            return Ok(uri.clone());
        }
        #[cfg(test)]
        {
            self.workspace_uri_resolutions += 1;
        }
        let uri = workspace_uri(self.project_root, path, role)?;
        self.workspace_uris[role as usize].insert(path.to_owned(), uri.clone());
        Ok(uri)
    }

    pub(crate) fn finish(mut self) -> Result<SemanticSnapshot, SnapshotError> {
        self.resolve_symbols()?;
        crate::link::modules_from(&mut self.snapshot, self.first_module);
        self.capture_node_types()?;
        self.capture_calls_and_constants()?;
        let mut seeds = nts_semantic_schema::reachability::for_frontend_modules(
            &self.snapshot,
            self.first_module,
            self.first_node,
        )
        .seeds();
        seeds.extend(self.capture_supplied_classes()?);
        self.expand_types(seeds)?;
        self.resolve_symbol_edges()?;
        let bound =
            crate::bindings::bound_types_from(&self.snapshot, self.first_node, self.first_type);
        if self.first_node == 0 {
            self.snapshot.bound_types = bound;
            self.snapshot.validate()?;
        } else {
            self.snapshot.bound_types.extend(bound);
        }
        Ok(self.snapshot)
    }

    /// Planning borrows this capture's syntax instead of decoding every file
    /// again. When it adds no roots, `finish` consumes this exact arena.
    pub(crate) fn world(&self, has_node_timers: bool) -> crate::planning::SourceWorld<'_> {
        debug_assert_eq!(self.first_node, 0);
        crate::planning::SourceWorld {
            has_node_timers,
            nodes: &self.snapshot.nodes,
            sources: &self.snapshot.sources,
            modules: &self.snapshot.modules,
            semantics: &self.snapshot.semantics,
            types: crate::transform::NodeTypes::captured(
                &self.native_nodes,
                &self.snapshot,
                &self.nodes,
            ),
        }
    }
}

/// Each configuration that disabled a strict option, as a workspace URI.
fn strict_option_sources(
    project_root: &Utf8Path,
    sources: Vec<nts_frontend_tsrs::StrictOptionSource>,
) -> Result<Vec<nts_semantic_schema::StrictOptionSource>, SnapshotError> {
    sources
        .into_iter()
        .map(|source| {
            Ok(nts_semantic_schema::StrictOptionSource {
                name: source.name.to_owned(),
                configuration: workspace_uri(project_root, &source.configuration, PathRole::File)?,
                setting: source.setting.to_owned(),
            })
        })
        .collect()
}

fn arena_index(length: usize) -> Result<u32, SnapshotError> {
    u32::try_from(length)
        .map_err(|_| SnapshotError::Project("the semantic graph exceeds nts's arena range".into()))
}

/// What an absolute path names, which decides where its resolution starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum PathRole {
    /// A source file, read from disk or generated without a file of its own.
    File,
    /// A module symbol's name: its source file's path without the extension.
    /// It is never a file, so it is never looked up on disk.
    ModuleName,
}

fn workspace_uri(
    project_root: &Utf8Path,
    path: &Utf8Path,
    role: PathRole,
) -> Result<String, SnapshotError> {
    // Logical bundled-library names are already independent of the machine.
    if !path.is_absolute() {
        return Ok(format!("nts-workspace:///{path}"));
    }
    let path = canonical_source_path(path, role)?;
    let source: Vec<_> = path.components().collect();
    let root: Vec<_> = project_root.components().collect();
    let common = source.iter().zip(&root).take_while(|(a, b)| a == b).count();
    let relative = std::iter::repeat_n("..", root.len() - common)
        .chain(source[common..].iter().map(camino::Utf8Component::as_str))
        .collect::<Vec<_>>()
        .join("/");
    Ok(format!("nts-workspace:///{relative}"))
}

fn canonical_source_path(path: &Utf8Path, role: PathRole) -> Result<Utf8PathBuf, SnapshotError> {
    // A module name resolves from its file's directory and keeps its own last
    // component as written: looking the name up could only find an unrelated
    // entry (or a symlink) that happens to share it.
    if role == PathRole::ModuleName
        && let (Some(parent), Some(name)) = (path.parent(), path.file_name())
    {
        return Ok(canonical_source_path(parent, PathRole::File)?.join(name));
    }
    // A generated source may not exist on disk. Resolve its nearest real
    // ancestor, including symlinks.
    for ancestor in path.ancestors() {
        if let Ok(canonical) = ancestor.canonicalize_utf8() {
            let suffix = path.strip_prefix(ancestor).map_err(|error| {
                SnapshotError::Project(format!("cannot resolve source path {path}: {error}"))
            })?;
            return Ok(canonical.join(suffix));
        }
    }
    Err(SnapshotError::Project(format!(
        "cannot resolve source path {path}"
    )))
}
