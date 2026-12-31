//! Emit module binding writes and initialized-state checks for the reads and statements that use them.

use super::module_bindings::{EvaluationDisposition, InitializerDisposition, InitializerTarget};
use super::module_evaluation::ModuleRoles;
use super::{
    BinOp, Diagnostic, FuncBuilder, HirType, LoweringSnapshot, NodeId, OpKind, PatternScope, Place,
    PropertyKey, ValueId, declares_a_class, names_a_class_element, syntax,
};

/// Reads that happen before the module declaring them has evaluated.
///
/// This is the compile-time half of what node reports at runtime as
/// `ReferenceError: Cannot access 'x' before initialization`, and it is the one
/// thing a compiler can do here that a runtime cannot: node finds out when the
/// read executes, and only for the path it took.
///
/// The shape needs a cycle to exist at all. `b` importing `a` puts `a` first,
/// so a read in `b`'s module body is always safe -- unless `a` also imports
/// `b`, which is what lets the walk reach `b` first and leaves `a`'s bindings
/// in their dead zone while `b`'s body runs. That is why this arrived with
/// cycles rather than before them.
///
/// Without this the program compiles and is *wrong quietly*: a module-scope
/// binding is a global with a static initializer, so the read finds the
/// initializer rather than nothing, and the compiled program answers 7 where
/// node refuses to answer at all.
///
/// # What is and is not looked at
///
/// Only module-scope variable bindings, and only reads that module evaluation
/// actually performs. A read inside a function body is not one: by the time
/// anything calls it every module has evaluated, which is exactly how the
/// legal half of a cycle is written and why `tests/programs/module-cycle-late`
/// compiles.
///
/// A class is a dead-zone binding too, and is not checked here. Its heritage
/// clause is walked -- `class X extends Imported` does read at evaluation --
/// but the map is built from variable declarations, so nothing matches yet.
/// Instance property initializers are skipped for the opposite reason: they
/// run at construction, and treating them as evaluation would refuse programs
/// that are fine.
pub(super) fn dead_zone_reads(
    snapshot: &LoweringSnapshot<'_>,
    roles: &ModuleRoles,
    order: &[usize],
) -> Vec<Diagnostic> {
    let probe = FuncBuilder::probe(snapshot);

    let mut position = vec![usize::MAX; snapshot.modules.len()];
    for (rank, at) in order.iter().enumerate() {
        if let Some(slot) = position.get_mut(*at) {
            *slot = rank;
        }
    }

    // The modules each one imports statically, through others as well. Where an
    // `import()` evaluates a module outside them, its bindings are read through
    // the namespace that `import()` answers with, once it has evaluated.
    let imported = statically_reached(snapshot, roles.imported());
    let mut reached: Vec<Option<rustc_hash::FxHashSet<usize>>> = vec![None; snapshot.modules.len()];

    // Which module declares each module-scope binding. Keyed by the
    // declaration's own symbol, which is what an import alias resolves to.
    let mut declared_in: rustc_hash::FxHashMap<u32, usize> = rustc_hash::FxHashMap::default();
    for (at, module) in snapshot.modules.iter().enumerate() {
        for child in probe.children(module.root) {
            if probe.kind_of(child) != Some(syntax::VARIABLE_STATEMENT) {
                continue;
            }
            let mut names = Vec::new();
            probe.declared_symbols(child, &mut names);
            for symbol in names {
                declared_in.insert(symbol, at);
            }
        }
    }

    let mut found = Vec::new();
    for (at, module) in snapshot.modules.iter().enumerate() {
        let mine = position[at];
        for child in probe.children(module.root) {
            evaluated_reads(&probe, child, &mut |id| {
                let Some(symbol) = probe.node(id).symbol else {
                    return;
                };
                let target = probe.denoted_symbol(symbol);
                let Some(&declaring) = declared_in.get(&target.0) else {
                    return;
                };
                if declaring == at || position[declaring] <= mine {
                    return;
                }
                if imported.contains(&declaring)
                    && !reached[at]
                        .get_or_insert_with(|| statically_reached(snapshot, [at]))
                        .contains(&declaring)
                {
                    return;
                }
                let name = &snapshot.symbols[target.0 as usize].name;
                let file = snapshot
                    .sources
                    .get(snapshot.modules[declaring].file.0 as usize)
                    .map_or_else(|| "another module".to_owned(), |source| source.uri.clone());
                found.push(Diagnostic::error(
                    "NTS1004",
                    format!(
                        "`{name}` is read here while evaluating this module, and `{file}` -- \
                         which declares it -- has not been evaluated yet; the two modules \
                         import each other, so one of them runs first and this is the one. \
                         Node reports the same program as `ReferenceError: Cannot access \
                         '{name}' before initialization`, at the moment the read runs"
                    ),
                    probe.location(id),
                ));
            });
        }
    }
    found
}

/// `from`, and the modules they import by a static declaration, through others
/// as well.
fn statically_reached(
    snapshot: &LoweringSnapshot<'_>,
    from: impl IntoIterator<Item = usize>,
) -> rustc_hash::FxHashSet<usize> {
    let mut reached = rustc_hash::FxHashSet::default();
    let mut pending: Vec<usize> = from.into_iter().collect();
    while let Some(at) = pending.pop() {
        if reached.insert(at) {
            let imports = &snapshot.modules[at].imports;
            pending.extend(imports.iter().map(|target| target.0 as usize));
        }
    }
    reached
}

/// Identifiers a module's evaluation actually reads.
///
/// The walk stops at anything deferred. A function body runs when it is
/// called, not when the module is evaluated, and descending into one would
/// refuse the legal way to cross a cycle. An import clause names a binding
/// rather than reading it, and would otherwise report every import in a cycle
/// as a dead-zone read of itself.
fn evaluated_reads(probe: &FuncBuilder, id: NodeId, visit: &mut impl FnMut(NodeId)) {
    let Some(kind) = probe.kind_of(id) else {
        // A `NodeList` -- an argument list, a declaration list -- which has no
        // syntax kind. Stopping here truncated the walk at the first one, and
        // a variable declaration is reached through exactly one: the
        // initializer of `export const derived = imported + 1` was never
        // looked at, which is the shape the check exists for.
        for child in &probe.node(id).children {
            evaluated_reads(probe, *child, visit);
        }
        return;
    };
    match kind {
        syntax::FUNCTION_DECLARATION
        | syntax::ARROW_FUNCTION
        | syntax::METHOD_DECLARATION
        | syntax::CONSTRUCTOR
        | syntax::GET_ACCESSOR
        | syntax::SET_ACCESSOR
        | syntax::PROPERTY_DECLARATION
        | syntax::IMPORT_DECLARATION
        | syntax::EXPORT_DECLARATION
        | syntax::INTERFACE_DECLARATION => return,
        syntax::IDENTIFIER => visit(id),
        _ => {}
    }
    for child in &probe.node(id).children {
        evaluated_reads(probe, *child, visit);
    }
}

impl FuncBuilder<'_> {
    /// A potentially early access tests its binding, including a folded constant.
    pub(super) fn check_initialized(&mut self, id: NodeId, symbol: u32) -> Result<(), Diagnostic> {
        if self
            .initialization
            .uninitialized_local(id, symbol)
            .is_some()
        {
            return self.check_uninitialized_local(id, symbol);
        }
        if self.initialization.guards_capture(id, symbol)
            && let Some(cell) = self.class_cells.get(&symbol).copied()
        {
            self.request_capture(symbol);
            let origin = self.origin(id);
            let ready = self.push(
                OpKind::FieldGet {
                    object: cell,
                    field: 0,
                },
                HirType::Bool,
                origin,
            );
            return self.check_binding_ready(id, symbol, ready);
        }
        if !self.initialization.guards(id, symbol) {
            return Ok(());
        }
        let Some(flag) = self.module.initialized.get(&symbol).copied() else {
            return Ok(());
        };
        let origin = self.origin(id);
        let ready = self.push(OpKind::GlobalGet(flag), HirType::Bool, origin.clone());
        self.check_binding_ready(id, symbol, ready)
    }

    pub(super) fn check_binding_ready(
        &mut self,
        id: NodeId,
        symbol: u32,
        ready: ValueId,
    ) -> Result<(), Diagnostic> {
        let origin = self.origin(id);
        let unset = self.push(OpKind::ConstBool(false), HirType::Bool, origin.clone());
        let missing = self.push(
            OpKind::Binary {
                op: BinOp::Eq,
                lhs: ready,
                rhs: unset,
            },
            HirType::Bool,
            origin,
        );
        let name = self
            .snapshot
            .symbols
            .get(symbol as usize)
            .and_then(|record| record.name.public_name())
            .unwrap_or("");
        self.refuse_when(
            id,
            missing,
            "ReferenceError",
            &format!("Cannot access '{name}' before initialization"),
        )
    }

    pub(super) fn check_initialized_place(
        &mut self,
        id: NodeId,
        global: u32,
    ) -> Result<(), Diagnostic> {
        let symbol = self.module.initialized.keys().copied().find(|symbol| {
            self.module.variables.get(symbol) == Some(&global)
                && self.initialization.guards(id, *symbol)
        });
        if let Some(symbol) = symbol {
            self.check_initialized(id, symbol)?;
        }
        Ok(())
    }

    /// Static calls and field accesses need no class object, but still evaluate
    /// the class binding. Its readiness check cannot vanish with that object.
    pub(super) fn check_class_binding(&mut self, at: NodeId) -> Result<(), Diagnostic> {
        let at = self.through_assertions(at);
        if let Some(checked) = self.checked_computed_static_member(at) {
            let member = self.computed_static_member(at, checked)?;
            return self.check_computed_static_binding(at, &member);
        }
        if self.ambient_member_kind(at).is_some() || self.computed_namespace_callee(at) {
            let chain: Vec<_> = self.value_receiver_chain(at).collect();
            let receiver = chain.last().copied().unwrap_or(at);
            if let Some(member) = self.snapshot.ambient_members.get(&at)
                && member.kind == nts_semantic_schema::AmbientMemberKind::Static
                && let Some(target) = member.target
            {
                let reference = self.ambient_static_reference(at, target).ok_or_else(|| {
                    self.unsupported(at, super::construction::UNSUPPORTED_AMBIENT_STATIC)
                })?;
                self.read_constructor_binding(receiver, &reference)?;
            } else if let Some(reference) = self.referenced_value(receiver) {
                self.read_constructor_binding(receiver, &reference)?;
            }
            for access in chain.into_iter().rev() {
                self.evaluate_selected_member_key(access)?;
            }
            return Ok(());
        }
        let at = if matches!(
            self.kind_of(at),
            Some(syntax::PROPERTY_ACCESS_EXPRESSION | syntax::ELEMENT_ACCESS_EXPRESSION)
        ) {
            self.children(at).first().copied().unwrap_or(at)
        } else {
            at
        };
        let at = self.through_assertions(at);
        if let Some(symbol) = self.node(at).symbol {
            let symbol = self.denoted_symbol(symbol);
            if self
                .snapshot
                .symbols
                .get(symbol.0 as usize)
                .is_some_and(|record| {
                    record
                        .declarations
                        .iter()
                        .any(|at| self.kind_of(*at).is_some_and(declares_a_class))
                })
            {
                self.check_initialized(at, symbol.0)?;
            }
        }
        Ok(())
    }

    pub(super) fn check_computed_static_binding(
        &mut self,
        access: NodeId,
        member: &super::construction::ComputedStaticMember,
    ) -> Result<(), Diagnostic> {
        self.read_constructor_binding(member.receiver, &member.reference)?;
        let chain: Vec<_> = self.value_receiver_chain(access).collect();
        for link in chain.into_iter().rev() {
            self.evaluate_selected_member_key(link)?;
        }
        Ok(())
    }

    pub(super) fn mark_initialized(&mut self, at: NodeId, symbol: u32) {
        if self.is_terminated() {
            return;
        }
        if let Some(flag) = self.module.initialized.get(&symbol).copied() {
            let origin = self.origin(at);
            let ready = self.push(OpKind::ConstBool(true), HirType::Bool, origin.clone());
            self.push(
                OpKind::GlobalSet {
                    global: flag,
                    value: ready,
                },
                HirType::Void,
                origin,
            );
        }
    }

    /// A module-scope declaration, as the assignment it is.
    ///
    /// Not `lower_statement`: that would bind the name as a *local* of the
    /// initializer function, and every function that reads the name reads the
    /// global -- so the value would be computed, stored in a local, and thrown
    /// away, leaving the global at zero. The declaration and the store are the
    /// same line here.
    ///
    /// Declarations whose initializer folded to a constant need only readiness
    /// and any exception checks: their
    /// value is already in the artifact, either as the global's `initial` or,
    /// for a `const`, inlined at every read. `deferred` is exactly the set that
    /// needs code, which is why *that* decision is made once in
    /// `collect_module_scope` rather than re-derived here.
    ///
    /// The expression, though, comes from the declaration in hand rather than
    /// from the map: `deferred` is keyed by symbol, and one module-scope symbol
    /// can have several declarations.
    pub(super) fn lower_module_binding(
        &mut self,
        statement: NodeId,
        refused: &rustc_hash::FxHashSet<u32>,
    ) -> Result<(), Diagnostic> {
        // **Refused here rather than only in `collect_module_scope`, because a
        // refusal recorded against a *symbol* is reported where the name is
        // read — and a `using` binding often has no reader at all.** Its whole
        // purpose is the disposal at scope exit, so
        //
        //     using r = new R();
        //
        // mentions `r` exactly once. The collector's entry was correct and
        // silent, the declaration still lowered, and nothing said that
        // `[Symbol.dispose]` would not run. Refusing the *statement* is what
        // module evaluation reports.
        if self
            .ancestor(statement, syntax::VARIABLE_DECLARATION_LIST)
            .or_else(|| {
                self.children(statement)
                    .into_iter()
                    .find(|child| self.kind_of(*child) == Some(syntax::VARIABLE_DECLARATION_LIST))
            })
            .is_some_and(|list| {
                nts_semantic_schema::VariableKind::from_flags(self.node(list).flags).disposes()
            })
        {
            return Err(self.unsupported(
                statement,
                "a `using` declaration, whose scope-exit disposal",
            ));
        }
        for declaration in self.variable_declarations(statement) {
            let Some([Some(name), _, _, initializer]) = self.child_slots::<4>(declaration) else {
                return Err(
                    self.unsupported(declaration, "a module declaration of unexpected shape")
                );
            };
            let symbol = self.node(name).symbol;
            if let Some(initializer) = initializer {
                match self.initializer_disposition(declaration)? {
                    EvaluationDisposition::Static => {
                        if symbol.is_some()
                            && !self.evaluate_a_class_initializer(Some(initializer))?
                            && self.initialization.can_raise_at(initializer)
                        {
                            self.lower_expression(initializer)?;
                        }
                    }
                    EvaluationDisposition::Deferred(InitializerTarget::Destructure) => {
                        self.lower_destructured_module_binding(
                            name,
                            initializer,
                            PatternScope::Module,
                        )?;
                    }
                    EvaluationDisposition::Deferred(InitializerTarget::Global(global)) => {
                        // This root was reported by the initializer probe before
                        // any body could compile against the unwritten value.
                        if symbol.is_some_and(|symbol| refused.contains(&symbol.0)) {
                            continue;
                        }
                        let global = *global;
                        let want = self.module.types[global as usize].clone();
                        let value = self.lower_module_binding_initializer(initializer, global)?;
                        let value = self.coerce(value, &want, declaration)?;
                        self.write_place(declaration, &Place::Global(global), value)?;
                    }
                    EvaluationDisposition::Unsupported(_storage_reason) => {
                        if matches!(
                            self.kind_of(name),
                            Some(syntax::OBJECT_BINDING_PATTERN | syntax::ARRAY_BINDING_PATTERN)
                        ) {
                            let bindings = self.bindings.clone();
                            let result = self.lower_destructured_module_binding(
                                name,
                                initializer,
                                PatternScope::ModuleEffects,
                            );
                            self.bindings = bindings;
                            result?;
                        } else {
                            self.lower_initializer_effects(initializer)?;
                        }
                    }
                }
            }
            if let Some(symbol) = symbol {
                self.mark_initialized(declaration, symbol.0);
            }
        }
        Ok(())
    }

    fn initializer_disposition(
        &self,
        declaration: NodeId,
    ) -> Result<&InitializerDisposition, Diagnostic> {
        let disposition = self.module.initializers.get(&declaration);
        debug_assert!(
            disposition.is_some(),
            "initialized declaration has no evaluation disposition: {:?}",
            self.location(declaration)
        );
        disposition.ok_or_else(|| {
            self.unsupported(
                declaration,
                "an initialized declaration with no evaluation disposition",
            )
        })
    }

    pub(super) fn lower_initializer_effects(
        &mut self,
        initializer: NodeId,
    ) -> Result<(), Diagnostic> {
        let initializer = self.through_assertions(initializer);
        if let Some(result) = self.lower_named_reference_effects(initializer) {
            return result;
        }
        self.lower_for_its_effects(initializer)
    }

    pub(super) fn lower_module_binding_initializer(
        &mut self,
        initializer: NodeId,
        global: u32,
    ) -> Result<ValueId, Diagnostic> {
        let want = self.module.types[global as usize].clone();
        if self.module.null_globals.contains_key(&global) {
            // Collection proved this is a null literal. Its slot supplies
            // the representation even if an unreachable read inferred `never`.
            return self.absent_at(OpKind::ConstNull, Some(want), initializer);
        }
        self.lower_expecting(initializer, &want)
    }

    /// **A class whose heritage is never a constructor throws as it is
    /// defined.** `ClassDefinitionEvaluation` evaluates the `extends` operand
    /// and throws a `TypeError` when it is not a constructor (15.7.14, step
    /// 8.g). An arrow function, async or not, has no `[[Construct]]` whatever
    /// it closes over, so `class extends (() => {}) {}` is known to throw from
    /// its syntax alone. TypeScript refuses it (TS2507); unchecked JavaScript
    /// may write it. Answers the operand.
    pub(super) fn heritage_never_constructs(&self, class: NodeId) -> Option<NodeId> {
        let operand = self.through_parentheses(self.extends_operand(class)?);
        (self.kind_of(operand) == Some(syntax::ARROW_FUNCTION)).then_some(operand)
    }

    fn throw_invalid_heritage(&mut self, arrow: NodeId) -> Result<(), Diagnostic> {
        use nts_semantic_schema::JsText;

        let source = self.node(arrow).text.as_ref().ok_or_else(|| {
            self.unsupported(
                arrow,
                "an arrow used as heritage without captured source text",
            )
        })?;
        let units = source.utf16();
        // V8's diagnostic formatter caps function source at 128 UTF-16 units.
        let source = if units.len() > 128 {
            JsText::from_utf16(
                units[..111]
                    .iter()
                    .copied()
                    .chain("...<omitted>...".encode_utf16())
                    .chain(units[units.len() - 2..].iter().copied())
                    .collect(),
            )
        } else {
            source.clone()
        };
        let message = JsText::from("Class extends value ")
            .concat(&source)
            .concat(&" is not a constructor or null".into());
        let message = self.push(
            OpKind::ConstString(message),
            HirType::Managed(super::ManagedType::String),
            self.origin(arrow),
        );
        self.throw_provided_error_text(arrow, "TypeError", message)
    }

    /// The static member of `class` named `prototype`, where it has one.
    ///
    /// Defining one throws `TypeError` -- [`Self::lower_static_fields`] throws
    /// it -- and a field so named gets no global from `collect_static_fields`,
    /// where it took the name of the class's own prototype: an initial value of
    /// 42 in a slot typed as the prototype object, which the JVM's verifier
    /// refused at load (tests/outcomes/a-static-field-named-prototype).
    ///
    /// Only a computed key reaches here, since `static prototype` is an early
    /// error, and only a constant one is seen: a key the program computes is
    /// never evaluated (tests/outcomes/a-computed-field-key-is-never-evaluated).
    pub(super) fn static_named_prototype(&self, class: NodeId) -> Option<NodeId> {
        self.children(class).into_iter().find(|member| {
            names_a_class_element(self.kind_of(*member))
                && self
                    .node(*member)
                    .modifiers
                    .contains(nts_semantic_schema::DeclarationModifiers::STATIC)
                && self.member_name(*member).as_deref() == Some("prototype")
        })
    }

    /// The first member of `class` whose name the program computes, static or
    /// not: `[prefix + n]`, a key no checker can name, as against `["k"]`, a
    /// literal-typed `const` or a `unique symbol` such as `Symbol.iterator`,
    /// each of which names one member ([`Self::names_one_member`]).
    ///
    /// Evaluating the class evaluates the key, once, and defines the member
    /// under whatever it answers -- which no layout here can hold. A field so
    /// keyed was dropped with no diagnostic, and its key never evaluated
    /// (tests/outcomes/a-computed-field-key-is-never-evaluated); a method so
    /// keyed refused only its own function, while the function evaluating
    /// the class ran on with the key's effect dropped.
    pub(super) fn member_named_at_run_time(&self, class: NodeId) -> Option<NodeId> {
        self.children(class).into_iter().find(|&member| {
            self.computed_class_member_key(member).is_some_and(|key| {
                !self.names_one_member(key) && self.sequenced_class_key(key).is_none()
            })
        })
    }

    /// A comma expression can run effects before yielding one known key.
    /// Use the same key the layout selects for the completed expression.
    pub(super) fn sequenced_class_key(&self, key: NodeId) -> Option<String> {
        let Some(PropertyKey::Name(name)) = self.checked_expression_key(key) else {
            return None;
        };
        let expression = self.through_parentheses(key);
        let children = self.children(expression);
        let [_, operator, rhs] = children.as_slice() else {
            return None;
        };
        (self.kind_of(expression) == Some(syntax::BINARY_EXPRESSION)
            && self.kind_of(*operator) == Some(syntax::COMMA_TOKEN)
            && self.proven_member_name(*rhs).as_deref() == Some(name.as_str()))
        .then_some(name)
    }

    fn lower_class_keys(&mut self, class: NodeId) -> Result<(), Diagnostic> {
        let prototype = self.static_named_prototype(class);
        for member in self.children(class) {
            if let Some(key) = self.computed_class_member_key(member) {
                self.lower_class_key(member, key)?;
            }
            if self.is_terminated() {
                break;
            }
            // The constructor's prototype cannot be redefined. This member
            // fails before any following key or static initializer runs.
            if prototype == Some(member) {
                return self.throw_provided_error(
                    member,
                    "TypeError",
                    "Classes may not have a static property named 'prototype'",
                );
            }
        }
        Ok(())
    }

    fn lower_class_key(&mut self, member: NodeId, key: NodeId) -> Result<(), Diagnostic> {
        if self.names_one_member(key) {
            return Ok(());
        }
        if let Some(name) = self.sequenced_class_key(key) {
            return self.lower_selected_public_key(key, &name).map(drop);
        }
        if self.ambient_in_operand(key).is_some() {
            self.lower_expression(key)?;
        }
        Err(self.unsupported(member, "a member whose name the program computes"))
    }

    pub(super) fn computed_class_member_key(&self, member: NodeId) -> Option<NodeId> {
        if !names_a_class_element(self.kind_of(member)) {
            return None;
        }
        let name = self.name_node(member)?;
        if self.kind_of(name) != Some(syntax::COMPUTED_PROPERTY_NAME) {
            return None;
        }
        self.children(name).first().copied()
    }

    pub(super) fn class_decorator(&self, class: NodeId) -> Option<NodeId> {
        self.children(class).into_iter().find_map(|part| {
            if self.kind_of(part) == Some(syntax::DECORATOR) {
                return Some(part);
            }
            if !names_a_class_element(self.kind_of(part))
                && self.kind_of(part) != Some(syntax::CONSTRUCTOR)
            {
                return None;
            }
            self.children(part)
                .into_iter()
                .find_map(|child| match self.kind_of(child) {
                    Some(syntax::DECORATOR) => Some(child),
                    // Legacy parameter decorators run at class definition too.
                    Some(syntax::PARAMETER) => self
                        .children(child)
                        .into_iter()
                        .find(|&modifier| self.kind_of(modifier) == Some(syntax::DECORATOR)),
                    _ => None,
                })
        })
    }

    pub(super) fn check_class_decorators(&self, class: NodeId) -> Result<(), Diagnostic> {
        match self.class_decorator(class) {
            Some(at) => Err(self.unsupported(at, "a class decorator")),
            None => Ok(()),
        }
    }

    /// A class's `static` field initializers, which run at class definition.
    ///
    /// Each initializer has its own disposition. Repeated definitions of the
    /// same property write its shared global in source order, interleaved with
    /// static blocks. A field without representable storage still runs its
    /// initializer for effects.
    pub(super) fn lower_static_fields(&mut self, class: NodeId) -> Result<(), Diagnostic> {
        self.lower_class_definition(class).map(drop)
    }

    pub(super) fn lower_class_definition(
        &mut self,
        class: NodeId,
    ) -> Result<Option<ValueId>, Diagnostic> {
        self.check_class_decorators(class)?;
        if self.probing_cut_writes()
            && self.children(class).into_iter().any(|child| {
                matches!(self.kind_of(child), Some(syntax::HERITAGE_CLAUSE))
                    || self.computed_class_member_key(child).is_some_and(|key| {
                        // Computing a property key and knowing its identity are
                        // different facts. This class path only consumes the
                        // identity, so the probe can certify literal keys alone.
                        !matches!(
                            self.kind_of(key),
                            Some(syntax::STRING_LITERAL | syntax::NUMERIC_LITERAL)
                        )
                    })
            })
        {
            return Err(self.unsupported(class, "an unresolved class definition in a cut"));
        }
        if let Some(operand) = self.heritage_never_constructs(class) {
            self.throw_invalid_heritage(operand)?;
            return Ok(None);
        }
        if let Some(base) = self.inline_heritage_class(class) {
            self.lower_module_heritage(base)?;
            self.lower_static_fields(base)?;
        } else {
            self.lower_ambient_heritage(class)?;
        }
        if self.is_terminated() {
            return Ok(None);
        }
        self.lower_class_keys(class)?;
        if self.is_terminated() {
            return Ok(None);
        }
        let record = self
            .class_record_type(class)?
            .map(|ty| self.allocate(ty, &self.origin(class)));
        let previous_this = self.this;
        if let Some(record) = record {
            self.class_environment.push((class, record));
            self.this = Some(record);
        }
        let result = self.lower_class_static_elements(class, record);
        if record.is_some() {
            self.this = previous_this;
            self.class_environment.pop();
        }
        result?;
        Ok(record)
    }

    fn lower_class_static_elements(
        &mut self,
        class: NodeId,
        record: Option<ValueId>,
    ) -> Result<(), Diagnostic> {
        for member in self.children(class) {
            // **A static element that throws ends the class's evaluation there.**
            // `ClassDefinitionEvaluation` runs the static elements in source order
            // and returns the abrupt completion at the one that produced it, so
            //
            //     try { class C { static { throw new Error("thrown") } static x = (ran = true) } }
            //     catch (e) { caught = e.message }
            //
            // leaves `ran` false in the language, and this loop ran the field
            // anyway: the throw terminated the block and the next member's ops were
            // appended past the terminator.
            //
            // Invisible until a class in a block could run its statics at all,
            // because at module scope an uncaught throw ends the program and there
            // is no later element to observe. Caught by the conformance lane's
            // recorded run on `statements/class/static-init-abrupt.js`, which is the
            // very case that fix was for -- the two halves of one commit, one
            // enabling the other's defect.
            if self.is_terminated() {
                break;
            }
            // **`static { … }` runs here too, and in this loop rather than
            // beside it.** The specification runs a class's static blocks and
            // its static field initialisers in one source order, so
            //
            //     class C { static a = 1; static { C.a += 1 } static b = C.a }
            //
            // depends on walking them together; two loops would be two orders.
            //
            // It lowered to **nothing at all** before this — not refused,
            // ignored — so `class C { static a = 0; static { C.a = 5 } }`
            // answered 0 where node answers 5, silently and on every backend.
            // The frontend knew the node all along: `name_of(176)` is `class
            // static block declaration`, and only the lowering had never been
            // told. That is the shape `super::unaccounted` exists to catch, and
            // it does not see this one because a static block declares no
            // symbol for it to miss.
            if self.kind_of(member) == Some(syntax::CLASS_STATIC_BLOCK) {
                for child in self.children(member) {
                    if self.kind_of(child) == Some(syntax::BLOCK) {
                        self.lower_statement(child)?;
                    }
                }
                continue;
            }
            let Some(initializer) = self.static_field_initializer(member) else {
                continue;
            };
            if let Some(record) = record {
                self.initialize_class_record_field(class, record, member, initializer)?;
                continue;
            }
            match self.initializer_disposition(member)? {
                EvaluationDisposition::Static => {}
                EvaluationDisposition::Deferred(InitializerTarget::Global(global)) => {
                    let global = *global;
                    let want = self.module.types[global as usize].clone();
                    let value = self.lower_expecting(initializer, &want)?;
                    let value = self.coerce(value, &want, member)?;
                    self.write_place(member, &Place::Global(global), value)?;
                }
                EvaluationDisposition::Deferred(InitializerTarget::Destructure) => {
                    return Err(self.unsupported(member, "a destructuring static field"));
                }
                EvaluationDisposition::Unsupported(_storage_reason) => {
                    if self.probing_cut_writes()
                        && self
                            .name_node(member)
                            .is_none_or(|name| self.literal_name(name).is_none())
                    {
                        return Err(
                            self.unsupported(member, "a static field without named storage")
                        );
                    }
                    self.lower_initializer_effects(initializer)?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn static_field_initializer(&self, member: NodeId) -> Option<NodeId> {
        if self.kind_of(member) != Some(syntax::PROPERTY_DECLARATION)
            || !super::is_static_member(self.snapshot, member)
        {
            return None;
        }
        let [_, _, _, _, initializer] = self.child_slots::<5>(member)?;
        initializer
    }

    /// `const [a, b] = pair` at module scope: destructure, then store.
    ///
    /// The reads are `bind_pattern`'s, unchanged — the same function that binds
    /// the same pattern inside a function body, with its defaults, its nested
    /// patterns and its rest elements. What differs is only where the values
    /// end up: a local binds them, and here each one is copied into the global
    /// `collect_module_scope` gave it.
    ///
    /// **Both halves walk the pattern with `pattern_names`.** The collector
    /// decides which names get storage and this decides which names get
    /// written, and if those two lists ever disagreed a name would have a
    /// global that nothing writes — storage reading as zero for ever, with no
    /// diagnostic. One walk, asked twice.
    fn lower_destructured_module_binding(
        &mut self,
        pattern: NodeId,
        initializer: NodeId,
        scope: PatternScope,
    ) -> Result<(), Diagnostic> {
        if matches!(scope, PatternScope::ModuleEffects)
            && let Some(result) = self.lower_builtin_pattern_effects(pattern, initializer)
        {
            return result;
        }
        let value = self.lower_expression(initializer)?;
        self.bind_pattern(pattern, value, scope)
    }
}
