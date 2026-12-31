//! Symbol resolution, including aliases and declarations in other source files.

use nts_frontend_tsrs::{
    AmbientReference, InternalName, JsString, Symbol, SymbolClassification, SymbolName,
};
use nts_semantic_schema::{
    AmbientAccess, AmbientGlobal, AmbientMember, AmbientValue, Library, NodeId, NodeKind,
    PropertyKey, SnapshotError, SymbolFlags, SymbolId, SymbolRecord, TypeId, ValueDeclaration,
    ValueProvenance, syntax,
};
use rustc_hash::FxHashSet;

use super::{Capture, PathRole, arena_index};

impl<'p> Capture<'p, '_> {
    pub(super) fn intern_symbol(&mut self, symbol: Symbol<'p>) -> Result<SymbolId, SnapshotError> {
        if let Some(id) = self.symbols.get(&symbol) {
            return Ok(*id);
        }
        let declarations: Vec<_> = symbol.declarations().collect();
        let (declaration_sites, captured) = self.symbol_declarations(&declarations)?;
        let classification = symbol.classification();
        let global = symbol.global_bindings();
        let flags = schema_flags(classification, global);
        if let Some(previous) = self.previous_provider_symbol(&captured, &declaration_sites, flags)
        {
            self.symbols.insert(symbol, previous);
            return Ok(previous);
        }
        let native_supplier = captured.iter().any(|node| {
            self.snapshot.nodes[node.0 as usize]
                .native
                .as_ref()
                .is_some_and(|native| {
                    native.abi.is_some()
                        || native.call.is_some()
                        || native.symbol.is_some()
                        || native.bound_by.is_some()
                })
        });
        let value_provenance =
            if global.value || (!native_supplier && symbol.ambient_global().is_some()) {
                let mut values = Vec::with_capacity(declarations.len());
                for &node in &declarations {
                    if let Some(site) = self.declaration_site(node)? {
                        let emits = node.value_declaration();
                        values.push(ValueDeclaration {
                            site,
                            library: Library::of_path(node.source_file().path().as_str()),
                            is_value: emits.is_some(),
                            emits: emits.unwrap_or(false),
                        });
                    }
                }
                values.sort_unstable_by_key(|value| value.site);
                values.dedup_by_key(|value| value.site);
                Some(ValueProvenance {
                    declarations: values,
                    ambient_global: None,
                })
            } else {
                None
            };
        let module = classification.module;
        let library = if captured.is_empty() {
            declarations
                .first()
                .and_then(|node| Library::of_path(node.source_file().path().as_str()))
        } else {
            None
        };
        let id = SymbolId(arena_index(self.snapshot.symbols.len())?);
        self.snapshot.symbols.push(SymbolRecord {
            builtin: symbol.builtin_binding().map(|binding| match binding {
                nts_frontend_tsrs::BuiltinBinding::Undefined => {
                    nts_semantic_schema::BuiltinBinding::Undefined
                }
                nts_frontend_tsrs::BuiltinBinding::NaN => nts_semantic_schema::BuiltinBinding::NaN,
                nts_frontend_tsrs::BuiltinBinding::Infinity => {
                    nts_semantic_schema::BuiltinBinding::Infinity
                }
                nts_frontend_tsrs::BuiltinBinding::GlobalThis => {
                    nts_semantic_schema::BuiltinBinding::GlobalThis
                }
                nts_frontend_tsrs::BuiltinBinding::Arguments => {
                    nts_semantic_schema::BuiltinBinding::Arguments
                }
            }),
            name: PropertyKey::Name(String::new()),
            flags,
            declarations: captured,
            declaration_sites,
            ty: None,
            aliased: None,
            owner: None,
            constructor_value: None,
            library,
            value_provenance,
        });
        self.symbols.insert(symbol, id);
        self.symbol_work.push(symbol);
        let mut name = self.property_key(symbol.name())?;
        if module && let PropertyKey::Name(text) = &mut name {
            *text = self.normalized_name(text)?;
        }
        self.snapshot.symbols[id.0 as usize].name = name;
        Ok(id)
    }

    fn symbol_declarations(
        &mut self,
        declarations: &[nts_frontend_tsrs::Node<'p>],
    ) -> Result<(Vec<nts_semantic_schema::DeclarationSite>, Vec<NodeId>), SnapshotError> {
        let mut declaration_sites = Vec::with_capacity(declarations.len());
        for &node in declarations {
            if let Some(site) = self.declaration_site(node)? {
                declaration_sites.push(site);
            }
        }
        declaration_sites.sort_unstable();
        declaration_sites.dedup();
        let mut captured: Vec<_> = declarations
            .iter()
            .filter_map(|node| self.nodes.get(node).copied())
            .collect();
        captured.sort_unstable();
        captured.dedup();
        Ok((declaration_sites, captured))
    }

    fn previous_provider_symbol(
        &self,
        captured: &[NodeId],
        declaration_sites: &[nts_semantic_schema::DeclarationSite],
        flags: SymbolFlags,
    ) -> Option<SymbolId> {
        if let Some(&first) = captured.first()
            && captured
                .iter()
                .all(|node| (node.0 as usize) < self.first_node)
            && let Some(previous) = self.snapshot.nodes[first.0 as usize].symbol
            && let record = &self.snapshot.symbols[previous.0 as usize]
            && record.flags == flags
            && record.declaration_sites == declaration_sites
        {
            return Some(previous);
        }
        None
    }

    pub(super) fn property_key(
        &mut self,
        name: SymbolName<'p>,
    ) -> Result<PropertyKey, SnapshotError> {
        Ok(match name {
            SymbolName::Plain(text) => {
                PropertyKey::Name(required_text(text, "symbol name")?.to_owned())
            }
            SymbolName::Private(text) => {
                PropertyKey::Private(required_text(text, "private name")?.to_owned())
            }
            SymbolName::Keyed(ty) => PropertyKey::Symbol(self.intern_type(ty)?),
            SymbolName::Internal(name) => {
                PropertyKey::Name(semantic_name(SymbolName::Internal(name))?)
            }
        })
    }

    fn resolve_ambient_read(
        &mut self,
        node: nts_frontend_tsrs::Node<'p>,
        ambient: Symbol<'p>,
        declaration: SymbolId,
    ) -> Result<(AmbientAccess, Option<Symbol<'p>>), SnapshotError> {
        let Some(supplier) = node.ambient_supplier(ambient) else {
            return Ok((AmbientAccess::Unbound, None));
        };
        let supplier_id = self.intern_symbol(supplier.symbol)?;
        if !self
            .snapshot
            .matches_ambient_supplier(declaration, supplier_id)
        {
            return Ok((AmbientAccess::Unbound, None));
        }
        if let Some((expected, actual)) = supplier.mismatch {
            return Ok((
                AmbientAccess::Incompatible {
                    supplier: supplier_id,
                    expected,
                    actual,
                },
                None,
            ));
        }
        // Keep the local binding for validation and use the ordinary checked
        // declaration for code, storage and initialization lookup.
        if let Some(export) = supplier.symbol.exported_declaration() {
            let export = self.intern_symbol(export)?;
            self.snapshot.symbols[supplier_id.0 as usize].aliased = Some(export);
        }
        Ok((AmbientAccess::Read(supplier_id), Some(supplier.symbol)))
    }

    pub(super) fn resolve_symbols(&mut self) -> Result<(), SnapshotError> {
        // The vector is arena/visitor order. The identity map is never iterated
        // to choose which symbol gets the next serialized ID.
        let mut members = Vec::new();
        for local in 0..self.native_nodes.len() {
            let index = self.first_node + local;
            if !self.queries[local].symbols {
                continue;
            }
            if let Some(node) = self.native_nodes[local]
                && let Some(symbol) = node.shorthand_value_symbol().or_else(|| node.symbol())
            {
                // In `{ x }` the property declaration owns the key symbol.
                // Its identifier child is a reference to the checked binding.
                let declaration = self.intern_symbol(symbol)?;
                self.snapshot.nodes[index].symbol = Some(declaration);
                let Some(reference) = node.ambient_reference(symbol) else {
                    continue;
                };
                let (access, mut runtime) = match reference {
                    AmbientReference::Read => {
                        self.resolve_ambient_read(node, symbol, declaration)?
                    }
                    AmbientReference::Write => (AmbientAccess::Write, None),
                };
                if let AmbientAccess::Read(supplier) = access {
                    self.snapshot.nodes[index].symbol = Some(supplier);
                }
                self.snapshot.ambient_values.insert(
                    NodeId(arena_index(index)?),
                    AmbientValue {
                        declaration,
                        access,
                    },
                );
                let mut receiver = node;
                while let Some((access, key)) = receiver.enclosing_member_access() {
                    let mut next = None;
                    if let Some(checked) = key.checked_member() {
                        let projected = runtime.and_then(|symbol| symbol.supplier_member(checked));
                        if let Some((kind, target)) = projected {
                            members.push((access, key, kind, Some(target)));
                            next = Some(target);
                        } else if let Some(kind) = checked.ambient_member_kind() {
                            members.push((access, key, kind, None));
                        }
                    }
                    receiver = access;
                    runtime = next;
                }
            }
        }
        // All ordinary symbols have been captured. A projected member now
        // supplies the same identity to reachability and every lowering path.
        for (access, key, kind, target) in members {
            let Some(&access) = self.nodes.get(&access) else {
                continue;
            };
            let target = target
                .map(|symbol| self.intern_symbol(symbol))
                .transpose()?;
            if let Some(target) = target {
                self.snapshot.nodes[access.0 as usize].symbol = Some(target);
                // A bracket expression keeps its own binding and is evaluated
                // before the projected access. A dot name belongs to the access.
                if self.snapshot.nodes[access.0 as usize].kind
                    == NodeKind::Syntax(syntax::PROPERTY_ACCESS_EXPRESSION)
                    && let Some(&key) = self.nodes.get(&key)
                {
                    self.snapshot.nodes[key.0 as usize].symbol = Some(target);
                }
            }
            self.snapshot
                .ambient_members
                .insert(access, AmbientMember { kind, target });
        }
        self.capture_ambient_key_members()?;
        for index in 0..self.files.len() {
            let (file, root) = self.files[index];
            if let Some(symbol) = file.module_symbol() {
                let module = self.intern_symbol(symbol)?;
                self.snapshot.nodes[root.0 as usize].symbol = Some(module);
                let mut exports = Vec::new();
                for exported in symbol.exports() {
                    let name = semantic_name(exported.name)?;
                    exports.push((name, self.intern_symbol(exported.symbol)?));
                }
                self.snapshot.modules[self.first_module + index].exports = exports;
            }
        }
        self.resolve_symbol_edges()
    }

    /// The type of each exported class as a value, where these files supply a
    /// library namespace: a program names the class through the library, so no
    /// node of it need be a use of the files' own class.
    pub(super) fn capture_supplied_classes(&mut self) -> Result<Vec<TypeId>, SnapshotError> {
        let mut types = Vec::new();
        if self.supplied.is_none() {
            return Ok(types);
        }
        for index in 0..self.files.len() {
            let Some(module) = self.files[index].0.module_symbol() else {
                continue;
            };
            for exported in module.exports() {
                let symbol = exported.symbol.alias_target().unwrap_or(exported.symbol);
                let id = self.intern_symbol(symbol)?;
                let declares_a_class = |node: &NodeId| {
                    self.snapshot.nodes[node.0 as usize].kind
                        == NodeKind::Syntax(syntax::CLASS_DECLARATION)
                };
                if self.snapshot.symbols[id.0 as usize].ty.is_none()
                    && self.snapshot.symbols[id.0 as usize]
                        .declarations
                        .iter()
                        .any(declares_a_class)
                {
                    let ty = self.intern_type(symbol.ty())?;
                    self.snapshot.symbols[id.0 as usize].ty = Some(ty);
                    types.push(ty);
                }
            }
        }
        Ok(types)
    }

    /// An ambient read in a key still belongs to that expression. Record the
    /// independently checked member on the access, as for a dot name. The
    /// receiver has no ambient redirection in this case.
    fn capture_ambient_key_members(&mut self) -> Result<(), SnapshotError> {
        let mut accesses = FxHashSet::default();
        for &reference in self.snapshot.ambient_values.keys() {
            if (reference.0 as usize) < self.first_node {
                continue;
            }
            let mut child = reference;
            while let Some(parent) = self.snapshot.nodes[child.0 as usize].parent {
                let record = &self.snapshot.nodes[parent.0 as usize];
                if record.kind == NodeKind::Syntax(syntax::ELEMENT_ACCESS_EXPRESSION)
                    && record.children.last() == Some(&child)
                    && !self.snapshot.ambient_members.contains_key(&parent)
                {
                    accesses.insert((parent, child));
                }
                child = parent;
            }
        }
        let mut accesses: Vec<_> = accesses.into_iter().collect();
        accesses.sort_unstable();
        for (access, key) in accesses {
            if let Some(member) = self
                .native_node(key)
                .and_then(nts_frontend_tsrs::Node::checked_member)
            {
                self.snapshot.nodes[access.0 as usize].symbol = Some(self.intern_symbol(member)?);
            }
        }
        Ok(())
    }

    /// The existing arena worklist also drains symbols discovered by type
    /// capture. Each edge/owner relation is queried once, without rescanning
    /// syntax or enumerating the checker's globals.
    pub(super) fn resolve_symbol_edges(&mut self) -> Result<(), SnapshotError> {
        while let Some(&symbol) = self.symbol_work.get(self.symbol_edges) {
            let id = self.symbols[&symbol];
            let record = &self.snapshot.symbols[id.0 as usize];
            if record.value_provenance.is_some()
                && !record.flags.contains(SymbolFlags::GLOBAL_VALUE)
                && let Some((global, identical_type)) = symbol.ambient_global()
            {
                let global = self.intern_symbol(global)?;
                let id = self.symbols[&symbol];
                if let Some(provenance) = &mut self.snapshot.symbols[id.0 as usize].value_provenance
                {
                    provenance.ambient_global = Some(AmbientGlobal {
                        symbol: global,
                        identical_type,
                    });
                }
            }
            if let Some(target) = symbol.alias_target() {
                let target = self.intern_symbol(target)?;
                let id = self.symbols[&symbol];
                self.snapshot.symbols[id.0 as usize].aliased = Some(target);
            }
            if let Some(owner) = symbol.owner() {
                let native_owner = owner;
                let owner = self.intern_symbol(native_owner)?;
                let id = self.symbols[&symbol];
                self.snapshot.symbols[id.0 as usize].owner = Some(owner);
                if self.constructor_owners.insert(native_owner)
                    && let Some(value) = native_owner.constructor_value()
                {
                    let value = self.intern_symbol(value)?;
                    // Type-only augmentation leaves the runtime constructor
                    // supplied by the library.
                    if self.snapshot.symbols[value.0 as usize].value_library()
                        == self.snapshot.symbols[owner.0 as usize].library.as_ref()
                    {
                        self.snapshot.symbols[owner.0 as usize].constructor_value = Some(value);
                    }
                }
            }
            self.symbol_edges += 1;
        }
        Ok(())
    }
}

pub(super) fn required_text<'p>(text: JsString<'p>, what: &str) -> Result<&'p str, SnapshotError> {
    text.utf8().ok_or_else(|| SnapshotError::Project(format!("a {what} containing unpaired UTF-16 code units, which nts's semantic names cannot represent")))
}

/// All upstream naming conventions have already been classified by the safe
/// adapter. Ordinary names stay exactly as written, including leading `_`.
pub(super) fn semantic_name(name: SymbolName<'_>) -> Result<String, SnapshotError> {
    Ok(match name {
        SymbolName::Plain(text) | SymbolName::Private(text) => {
            required_text(text, "symbol name")?.to_owned()
        }
        SymbolName::Internal(name) => match name {
            InternalName::Call => "call",
            InternalName::Constructor => "constructor",
            InternalName::New => "new",
            InternalName::Index => "index",
            InternalName::ExportStar => "export *",
            InternalName::Global => "global",
            InternalName::Missing => "missing",
            InternalName::Type => "anonymous type",
            InternalName::Object => "anonymous object",
            InternalName::JSXAttributes => "JSX attributes",
            InternalName::Class => "anonymous class",
            InternalName::Function => "anonymous function",
            InternalName::Computed => "computed member",
            InternalName::AssignmentDeclaration => "assignment declaration",
            InternalName::InstantiationExpression => "instantiation expression",
            InternalName::ImportAttributes => "import attributes",
            InternalName::ExportEquals => "export=",
            InternalName::Default => "default",
            InternalName::This => "this",
            InternalName::ModuleExports => "module.exports",
            InternalName::Other(text) => {
                return Err(SnapshotError::Project(format!(
                    "an unmodelled native internal symbol name: {:?}",
                    text.utf16()
                )));
            }
        }
        .to_owned(),
        SymbolName::Keyed(_) => {
            return Err(SnapshotError::Project(
                "a unique-symbol key where an ordinary identifier is required".into(),
            ));
        }
    })
}

fn schema_flags(
    class: SymbolClassification,
    global: nts_frontend_tsrs::GlobalBindings,
) -> SymbolFlags {
    let mut flags = SymbolFlags::default();
    for (present, flag) in [
        (class.variable, SymbolFlags::VARIABLE),
        (class.function, SymbolFlags::FUNCTION),
        (class.class, SymbolFlags::CLASS),
        (class.interface, SymbolFlags::INTERFACE),
        (class.type_alias, SymbolFlags::TYPE_ALIAS),
        (class.enum_, SymbolFlags::ENUM),
        (class.module, SymbolFlags::MODULE),
        (class.property, SymbolFlags::PROPERTY),
        (class.method, SymbolFlags::METHOD),
        (global.value, SymbolFlags::GLOBAL_VALUE),
        (global.type_, SymbolFlags::GLOBAL_TYPE),
    ] {
        if present {
            flags = flags.union(flag);
        }
    }
    flags
}

impl Capture<'_, '_> {
    /// Module names carry paths; arbitrary property keys do not.
    fn normalized_name(&mut self, name: &str) -> Result<String, SnapshotError> {
        let path = camino::Utf8Path::new(name.trim_matches('"'));
        if path.is_absolute() {
            self.workspace_uri(path, PathRole::ModuleName)
        } else {
            Ok(name.to_owned())
        }
    }
}
