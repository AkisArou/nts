//! Initialization order for module bindings, shared by representation selection,
//! exception analysis and lowering. A binding and an access are different facts:
//! one early reader needs a flag, while a reader reachable only later needs none.
//!
//! Function bodies are summarized once. At each initialization frontier a worklist
//! follows resolved calls and, for an unknown call, currently available function
//! values. Unknown calls do not make values created at a later frontier reachable.
//! Repeated calls reconsider the available values; a body's first invocation alone
//! cannot settle callbacks it may receive later.

use std::rc::Rc;

use crate::hir::{OpKind, Terminator, ValueId};
use nts_diagnostics::Diagnostic;
use nts_semantic_schema::{SymbolId, VariableKind, syntax};
use rustc_hash::{FxHashMap, FxHashSet};

use super::{
    Branch, ClosureInfo, FuncBuilder, HirType, ManagedType, NodeId, PrimitiveBuiltin,
    SemanticSnapshot, binds_its_own_this, children_in_the_body_of, children_that_run,
    declaration_initializer, declared_base_class, declares_a_class, evaluation_order,
    for_each_parts, implemented_member, instance_initializer, is_static_member, names_a_body,
    raising_callees_of, reads_a_name, the_constructor_declared_by, the_function_of,
};

#[derive(Debug, Clone, Copy)]
struct Binding {
    module: usize,
    declaration: NodeId,
    name: NodeId,
    lexical: bool,
    /// Whether the declaration stores a value: an initializer, or a class.
    /// A `var` or a `let` without one holds `undefined` until a store.
    stores: bool,
}

impl Binding {
    /// Whether a read can find this binding holding `undefined` before
    /// anything stored it: a `var`, which exists before its declaration runs,
    /// or a `let` declared without a value.
    fn starts_undefined(&self) -> bool {
        !self.lexical || !self.stores
    }
}

impl FuncBuilder<'_> {
    /// Reads and writes consult the same lexical cell's initialization state.
    /// A var write instead establishes assignment readiness and never uses it.
    pub(super) fn check_lexical_cell_ready(
        &mut self,
        at: NodeId,
        symbol: u32,
        cell: ValueId,
    ) -> Result<(), Diagnostic> {
        if self.in_closure
            && self.initialization.lexical_cell(symbol)
            && self
                .cell_of(symbol)
                .is_some_and(|index| self.is_guarded(index))
        {
            let origin = self.origin(at);
            let ready = self.push(
                OpKind::FieldGet {
                    object: cell,
                    field: 1,
                },
                HirType::Bool,
                origin,
            );
            self.check_binding_ready(at, symbol, ready)?;
        }
        Ok(())
    }

    pub(super) fn check_uninitialized_local(
        &mut self,
        at: NodeId,
        symbol: u32,
    ) -> Result<(), Diagnostic> {
        let origin = self.origin(at);
        let ready = self.push(OpKind::ConstBool(false), HirType::Bool, origin);
        self.check_binding_ready(at, symbol, ready)
    }

    /// Only a bare captured var read is answered locally. A call returning
    /// that value still needs undefined-capable result transport and stays a
    /// named stop until its representation is widened together with its ABI.
    pub(super) fn guarded_var_typeof(
        &mut self,
        at: NodeId,
        operand: NodeId,
    ) -> Option<Result<ValueId, Diagnostic>> {
        let operand = self.through_parentheses(operand);
        if !self.in_closure || self.kind_of(operand) != Some(syntax::IDENTIFIER) {
            return None;
        }
        let symbol = self.node(operand).symbol?.0;
        if !self.initialization.var_cell(symbol)
            || !self
                .cell_of(symbol)
                .is_some_and(|index| self.is_guarded(index))
        {
            return None;
        }
        let spelling = self.typeof_from_the_checkers_type(operand)?;
        let cell = self.lookup_binding(symbol)?;
        let origin = self.origin(at);
        let ready = self.push(
            OpKind::FieldGet {
                object: cell,
                field: 1,
            },
            HirType::Bool,
            origin.clone(),
        );
        let text = HirType::Managed(ManagedType::String);
        let initialized = if self.cell_payload_type(cell) == Some(HirType::Erased) {
            let payload = OpKind::FieldGet {
                object: cell,
                field: 0,
            };
            let held = self.push(payload, HirType::Erased, origin.clone());
            self.typeof_erased(at, held)
        } else {
            self.push(
                OpKind::ConstString(spelling.to_owned().into()),
                text.clone(),
                origin.clone(),
            )
        };
        let undefined = self.push(OpKind::ConstString("undefined".into()), text, origin);
        Some(self.lower_branching_value(
            at,
            ready,
            Branch::Value(initialized),
            Branch::Value(undefined),
        ))
    }

    /// Numeric and other narrow cells have no representation for var's entry
    /// value. This is an unsupported transport, never a lexical `ReferenceError`.
    pub(super) fn check_var_ready(&mut self, at: NodeId, symbol: u32, cell: ValueId) {
        if self.discards_result(at) {
            return;
        }
        let origin = self.origin(at);
        let ready = self.push(
            OpKind::FieldGet {
                object: cell,
                field: 1,
            },
            HirType::Bool,
            origin,
        );
        self.stop_unless_var_ready(at, symbol, ready);
    }

    /// A `var`, or a `let` declared without a value, read where nothing may
    /// have stored it yet, by a use that cannot take the `undefined` it holds
    /// then: a stop that names it, never a value.
    pub(super) fn stop_unless_var_ready(&mut self, at: NodeId, symbol: u32, ready: ValueId) {
        let origin = self.origin(at);
        let (carry_on, refused) = (self.new_block(), self.new_block());
        self.terminate(Terminator::Branch {
            cond: ready,
            then_target: carry_on,
            then_args: Vec::new(),
            else_target: refused,
            else_args: Vec::new(),
        });
        self.switch_to(refused);
        let name = &self.snapshot.symbols[symbol as usize].name;
        let declared = self
            .type_of(at)
            .and_then(|ty| self.spelling_for(&ty))
            .map_or_else(|| self.describe_node(at), str::to_owned);
        let binding = match self.snapshot.symbols[symbol as usize]
            .declarations
            .first()
            .map(|declaration| self.declaration_kind(*declaration))
        {
            Some(VariableKind::Let) => "let",
            _ => "var",
        };
        let reason = format!(
            "`{name}` ({binding}) was read before its assignment; JS gives undefined here, \
             which this compiler cannot carry where `{name}`'s type is {declared}"
        );
        let what = self.push(
            OpKind::ConstString(reason.into()),
            HirType::Managed(ManagedType::String),
            origin.clone(),
        );
        self.runtime_call("nts_refused", vec![what], HirType::Void, origin);
        self.terminate(Terminator::Unreachable);
        self.switch_to(carry_on);
    }
}

/// The result contains only source facts, never global indices or emitted names.
/// Builders share it rather than cloning a table of access sites for every copy.
#[derive(Debug, Default)]
pub(super) struct Analysis {
    bindings: FxHashMap<u32, Binding>,
    early: FxHashSet<u32>,
    guarded: FxHashSet<(NodeId, u32)>,
    /// Accesses of a module `var`, or of a `let` declared without a value,
    /// that module evaluation can make before anything stores the binding.
    /// Not a `ReferenceError`: such a read is `undefined`.
    unassigned_reads: FxHashSet<(NodeId, u32)>,
    /// The bindings of [`Self::unassigned_reads`].
    read_unassigned: FxHashSet<u32>,
    /// Such bindings module evaluation never stores: any read of one, from a
    /// function called later included, can find it `undefined`.
    never_stored: FxHashSet<u32>,
    /// Ancestors within the same executable body. Folding one of these would
    /// discard a TDZ or checked assertion exception, even for a known constant.
    guarded_expressions: FxHashSet<NodeId>,
    flagged_declarations: FxHashSet<NodeId>,
    cyclic: FxHashSet<usize>,
    unassigned_cells: FxHashMap<u32, NodeId>,
    unassigned_cell_reads: FxHashSet<(NodeId, u32)>,
    lexical_cells: FxHashSet<u32>,
    var_cells: FxHashSet<u32>,
    ready_cells: FxHashSet<u32>,
    captured_guards: FxHashSet<(NodeId, u32)>,
    class_readiness: FxHashSet<u32>,
    /// Direct accesses which execute before their own lexical initialization.
    /// Shared by read lowering, assignment places and source throwing effects.
    uninitialized_locals: FxHashMap<(NodeId, u32), NodeId>,
}

impl Analysis {
    pub(super) fn uninitialized_local(&self, at: NodeId, symbol: u32) -> Option<NodeId> {
        self.uninitialized_locals.get(&(at, symbol)).copied()
    }

    fn direct_lexical_accesses(&mut self, probe: &FuncBuilder) {
        let mut head_sources = FxHashMap::default();
        for (index, node) in probe.snapshot.nodes.iter().enumerate() {
            let Ok(index) = u32::try_from(index) else {
                continue;
            };
            let at = NodeId(index);
            if !reads_a_name(probe, at) || !runtime_reference(probe, at) {
                continue;
            }
            let Some(symbol) = node.symbol else { continue };
            let Some(record) = probe.snapshot.symbols.get(symbol.0 as usize) else {
                continue;
            };
            let [declaration] = record.declarations.as_slice() else {
                continue;
            };
            if !matches!(
                probe.kind_of(*declaration),
                Some(
                    syntax::VARIABLE_DECLARATION
                        | syntax::BINDING_ELEMENT
                        | syntax::CLASS_DECLARATION
                )
            ) || !(probe.kind_of(*declaration) == Some(syntax::CLASS_DECLARATION)
                || matches!(
                    probe.variable_kind(*declaration),
                    Some(VariableKind::Let | VariableKind::Const)
                ))
                || execution_owner(probe, at) != execution_owner(probe, *declaration)
            {
                continue;
            }
            let name = if probe.kind_of(*declaration) == Some(syntax::BINDING_ELEMENT) {
                super::binding_element_parts(probe, *declaration).map(|(_, binding, _)| binding)
            } else {
                probe.children(*declaration).into_iter().next()
            };
            if name == Some(at) || inner_class_binding(probe, at, *declaration) {
                continue;
            }
            let accessed = node.origin.location;
            let declared = probe.node(*declaration).origin.location;
            if accessed.file != declared.file {
                continue;
            }
            // In the declaring execution, an access before the declaration's
            // initialization finishes cannot have a ready binding. Deferred
            // bodies instead use the captured cell's runtime readiness.
            let premature = accessed.span.start < declared.span.end || {
                // A lexical loop head has an uninitialized environment while
                // its source runs. Keep this interval distinct from defaults
                // inside the pattern: [x, y=x] initializes x before reading it.
                let source = *head_sources
                    .entry(*declaration)
                    .or_insert_with(|| head_source_of(probe, *declaration));
                source.is_some_and(|source| {
                    let source = probe.node(source).origin.location;
                    accessed.file == source.file
                        && accessed.span.start >= source.span.start
                        && accessed.span.start < source.span.end
                })
            };
            if premature {
                self.uninitialized_locals
                    .insert((at, symbol.0), *declaration);
                self.preserve_effect(probe, at);
            }
        }
    }

    pub(super) fn guards(&self, at: NodeId, symbol: u32) -> bool {
        self.guarded.contains(&(at, symbol))
    }

    pub(super) fn can_raise_at(&self, at: NodeId) -> bool {
        self.guarded_expressions.contains(&at)
    }

    pub(super) fn has_unassigned_cells(&self) -> bool {
        !self.unassigned_cells.is_empty()
    }

    pub(super) fn unassigned_cell(&self, symbol: u32) -> Option<NodeId> {
        self.unassigned_cells.get(&symbol).copied()
    }

    pub(super) fn may_read_unassigned_cell(&self, at: NodeId, symbol: u32) -> bool {
        self.unassigned_cell_reads.contains(&(at, symbol))
    }

    pub(super) fn lexical_cell(&self, symbol: u32) -> bool {
        self.lexical_cells.contains(&symbol)
    }

    pub(super) fn var_cell(&self, symbol: u32) -> bool {
        self.var_cells.contains(&symbol)
    }

    pub(super) fn cell_needs_guard(&self, symbol: u32) -> bool {
        !self.ready_cells.contains(&symbol)
    }

    pub(super) fn guards_capture(&self, at: NodeId, symbol: u32) -> bool {
        self.captured_guards.contains(&(at, symbol))
    }

    pub(super) fn class_cell(&self, symbol: u32) -> bool {
        self.class_readiness.contains(&symbol)
    }

    pub(super) fn proven_ready(&self, symbol: u32) -> bool {
        self.bindings.get(&symbol).is_some_and(|binding| {
            !self.early.contains(&symbol) && !self.cyclic.contains(&binding.module)
        })
    }

    pub(super) fn flagged(&self) -> impl Iterator<Item = (u32, NodeId)> + '_ {
        self.early.iter().filter_map(|symbol| {
            let binding = self.bindings.get(symbol)?;
            binding.lexical.then_some((*symbol, binding.name))
        })
    }

    /// The module bindings some read can find holding `undefined`, before
    /// anything stored them, with the name each declares.
    pub(super) fn unassigned_bindings(&self) -> impl Iterator<Item = (u32, NodeId)> + '_ {
        self.read_unassigned
            .iter()
            .chain(self.never_stored.difference(&self.read_unassigned))
            .filter_map(|symbol| Some((*symbol, self.bindings.get(symbol)?.name)))
    }

    /// Whether this access can find a module binding holding `undefined`
    /// before anything stored it, as far as module evaluation's order says:
    /// one it makes before the first store, or any access of a binding it
    /// never stores. A store earlier in the reading body can still prove the
    /// read later ([`FuncBuilder::stored_before`]).
    pub(super) fn may_read_unassigned(&self, at: NodeId, symbol: u32) -> bool {
        self.never_stored.contains(&symbol) || self.unassigned_reads.contains(&(at, symbol))
    }

    /// The binding and source spelling of a callable slot that may be empty
    /// at this load. Source effects and call lowering share the same answer.
    pub(super) fn unassigned_callback(
        &self,
        probe: &FuncBuilder,
        read: NodeId,
    ) -> Option<(u32, NodeId)> {
        let read = probe.through_parentheses(read);
        let symbol = identifier_binding(probe, read)?;
        if !self.may_read_unassigned(read, symbol) || probe.stored_before(read, symbol) {
            return None;
        }
        let binding = self.bindings.get(&symbol)?;
        super::module_binding_types::late_callback_type(probe, binding.declaration, binding.name)?;
        Some((symbol, binding.name))
    }

    /// An early access can read a var or write it. In either case its
    /// initializer has to run at the declaration.
    pub(super) fn accessed_before_declaration(&self, symbol: u32) -> bool {
        self.early.contains(&symbol)
    }

    pub(super) fn guards_declaration(&self, declaration: NodeId) -> bool {
        self.flagged_declarations.contains(&declaration)
    }

    fn captured_cells(
        &mut self,
        probe: &FuncBuilder,
        closures: &[ClosureInfo],
        readers: &PrivateReaders,
    ) {
        self.var_cells = super::guarded_symbols(closures)
            .into_iter()
            .filter(|symbol| {
                probe
                    .snapshot
                    .symbols
                    .get(*symbol as usize)
                    .is_some_and(|record| {
                        !record.declarations.is_empty()
                            && record.declarations.iter().all(|declaration| {
                                probe.variable_kind(*declaration) == Some(VariableKind::Var)
                            })
                    })
            })
            .collect();
        self.class_readiness = closures
            .iter()
            .filter(|closure| closure.refusal.is_none())
            .flat_map(|closure| &closure.captures)
            .filter(|capture| capture.readiness_only)
            .map(|capture| capture.symbol)
            .collect();
        self.lexical_cells = super::guarded_symbols(closures)
            .into_iter()
            .filter(|symbol| {
                probe
                    .snapshot
                    .symbols
                    .get(*symbol as usize)
                    .is_some_and(|record| {
                        record.declarations.iter().any(|declaration| {
                            super::parameter_entries::parameter_declaration(probe, *declaration)
                                .and_then(|parameter| probe.syntactic_parent(parameter))
                                .is_some_and(|owner| probe.closures.needs_parameter_entry(owner))
                        }) || (!record.declarations.is_empty()
                            && record.declarations.iter().all(|declaration| {
                                probe.kind_of(*declaration) == Some(syntax::CLASS_DECLARATION)
                                    || matches!(
                                        probe.variable_kind(*declaration),
                                        Some(VariableKind::Let | VariableKind::Const)
                                    )
                            }))
                    })
            })
            .collect();
        self.ready_cells = cells_proven_ready(probe, closures, &self.lexical_cells, readers);
        // A captured lexical read can throw even though its enclosing function
        // contains no explicit throw. Publish the effect before raising copies
        // are selected, and retain it through typeof and constant folding.
        for closure in closures.iter().filter(|closure| closure.refusal.is_none()) {
            if !closure.captures.iter().any(|capture| {
                self.lexical_cell(capture.symbol) && self.cell_needs_guard(capture.symbol)
            }) {
                continue;
            }
            let mut subtree = Vec::new();
            probe.subtree(closure.node, &mut subtree);
            for at in subtree {
                if reads_a_name(probe, at)
                    && probe.node(at).symbol.is_some_and(|symbol| {
                        self.lexical_cell(symbol.0)
                            && self.cell_needs_guard(symbol.0)
                            && closure
                                .captures
                                .iter()
                                .any(|capture| capture.symbol == symbol.0)
                    })
                {
                    if let Some(symbol) = probe.node(at).symbol {
                        self.captured_guards.insert((at, symbol.0));
                    }
                    self.preserve_effect(probe, at);
                }
            }
        }
    }

    fn guard(&mut self, probe: &FuncBuilder, at: NodeId, symbol: u32) {
        self.flagged_declarations
            .insert(self.bindings[&symbol].declaration);
        self.guarded.insert((at, symbol));
        // Stores and compound operations lower at their operator node. Retain
        // the binding identity, so a different access in that expression cannot
        // cause a guard on its assignment target.
        if probe.stands_on_the_target_side(at)
            && let Some(parent) = probe.node(at).parent
        {
            self.guarded.insert((parent, symbol));
        }
        self.preserve_effect(probe, at);
    }

    fn preserve_effect(&mut self, probe: &FuncBuilder, at: NodeId) {
        for ancestor in std::iter::successors(Some(at), |at| probe.node(*at).parent) {
            if !self.guarded_expressions.insert(ancestor) {
                break;
            }
            if names_a_body(probe.kind_of(ancestor))
                || probe.kind_of(ancestor).is_some_and(declares_a_class)
            {
                break;
            }
        }
    }
}

fn syntax_parent(probe: &FuncBuilder, at: NodeId) -> Option<NodeId> {
    std::iter::successors(probe.node(at).parent, |at| probe.node(*at).parent)
        .find(|at| probe.kind_of(*at).is_some())
}

pub(super) fn head_source_of(probe: &FuncBuilder, declaration: NodeId) -> Option<NodeId> {
    let list = probe.ancestor(declaration, syntax::VARIABLE_DECLARATION_LIST)?;
    let parent = syntax_parent(probe, list)?;
    if !matches!(
        probe.kind_of(parent),
        Some(syntax::FOR_IN_STATEMENT | syntax::FOR_OF_STATEMENT)
    ) {
        return None;
    }
    let (_, [head, source, _]) = for_each_parts(probe, parent)?;
    (head == list).then_some(source)
}

/// The body whose execution evaluates `at`: the nearest function, method,
/// accessor or constructor around it, or the instance field initializer it
/// sits in; `None` at module scope.
///
/// Syntactic: a promise executor is a body of its own here, which is what the
/// direct lexical accesses below ask about. Where a *builder's* scope is the
/// question, ask [`lowered_owner`].
pub(super) fn execution_owner(probe: &FuncBuilder, at: NodeId) -> Option<NodeId> {
    owner_of(probe, at, false)
}

/// The body whose builder lowers `at`: [`execution_owner`], except that a
/// promise executor is lowered inline by the builder of the body around it
/// ([`inline_executor`]), so it is that body's.
///
/// Where an assignment to a name writes asks this
/// ([`FuncBuilder::place_for_symbol`]): a hoisted `var` of the enclosing
/// function first written inside its executor is the builder's own local.
pub(super) fn lowered_owner(probe: &FuncBuilder, at: NodeId) -> Option<NodeId> {
    owner_of(probe, at, true)
}

fn owner_of(probe: &FuncBuilder, at: NodeId, through_executors: bool) -> Option<NodeId> {
    let mut child = at;
    for parent in std::iter::successors(probe.node(at).parent, |at| probe.node(*at).parent) {
        if (names_a_body(probe.kind_of(parent))
            && !(through_executors && inline_executor(probe, parent)))
            || probe.kind_of(parent) == Some(syntax::CONSTRUCTOR)
            || instance_initializer(probe, parent) == Some(child)
        {
            return Some(parent);
        }
        child = parent;
    }
    None
}

/// A promise executor, `new Promise((resolve) => ...)`: an arrow the builder
/// of the body around it lowers inline where the promise is built, so it
/// shares that body's bindings and runs once, synchronously.
pub(super) fn inline_executor(probe: &FuncBuilder, at: NodeId) -> bool {
    probe.kind_of(at) == Some(syntax::ARROW_FUNCTION)
        && syntax_parent(probe, at).is_some_and(|parent| {
            probe.kind_of(parent) == Some(syntax::NEW_EXPRESSION)
                && probe.arguments_of(parent).first() == Some(&at)
                && matches!(
                    probe.type_of(parent),
                    Some(HirType::Managed(ManagedType::Promise(_)))
                )
        })
}

fn inner_class_binding(probe: &FuncBuilder, at: NodeId, declaration: NodeId) -> bool {
    // The inner class name is ready while static elements run, but not in
    // heritage. Module and direct-local accesses ask this same question.
    if !probe.kind_of(declaration).is_some_and(declares_a_class) {
        return false;
    }
    for ancestor in std::iter::successors(probe.node(at).parent, |at| probe.node(*at).parent) {
        if probe.kind_of(ancestor) == Some(syntax::HERITAGE_CLAUSE) {
            return false;
        }
        if ancestor == declaration {
            return true;
        }
    }
    false
}

pub(super) fn reentered_scope(probe: &FuncBuilder, declaration: NodeId) -> bool {
    for at in std::iter::successors(probe.node(declaration).parent, |at| probe.node(*at).parent) {
        if !inline_executor(probe, at)
            && (names_a_body(probe.kind_of(at))
                || probe.kind_of(at).is_some_and(binds_its_own_this))
        {
            break;
        }
        if matches!(
            probe.kind_of(at),
            Some(
                syntax::FOR_STATEMENT
                    | syntax::FOR_IN_STATEMENT
                    | syntax::FOR_OF_STATEMENT
                    | syntax::WHILE_STATEMENT
                    | syntax::DO_STATEMENT
            )
        ) {
            return true;
        }
    }
    false
}

pub(super) fn runtime_reference(probe: &FuncBuilder, at: NodeId) -> bool {
    for parent in std::iter::successors(probe.node(at).parent, |at| probe.node(*at).parent) {
        if probe.kind_of(parent).is_some_and(syntax::is_type_node) {
            return false;
        }
        if names_a_body(probe.kind_of(parent)) {
            break;
        }
    }
    true
}

/// A declaration directly in a function body runs before every later source
/// statement in that body. If its initializer throws, none of those statements
/// executes. A nested block or loop does not establish that same fact.
fn unconditional_owner(probe: &FuncBuilder, declaration: NodeId) -> Option<NodeId> {
    let statement = if probe.kind_of(declaration) == Some(syntax::VARIABLE_DECLARATION) {
        probe.ancestor(declaration, syntax::VARIABLE_STATEMENT)?
    } else {
        declaration
    };
    let block = syntax_parent(probe, statement)?;
    if probe.kind_of(block) != Some(syntax::BLOCK) {
        return None;
    }
    let owner = syntax_parent(probe, block)?;
    names_a_body(probe.kind_of(owner)).then_some(owner)
}

/// Source uses of callable bindings, indexed once before closure collection.
/// The same proof serves capture selection and initialization effects.
#[derive(Debug, Default)]
pub(super) struct PrivateReaders {
    mentions: FxHashMap<u32, Vec<NodeId>>,
}

impl PrivateReaders {
    pub(super) fn new(probe: &FuncBuilder) -> Self {
        let mut result = Self::default();
        for (index, node) in probe.snapshot.nodes.iter().enumerate() {
            let Ok(index) = u32::try_from(index) else {
                continue;
            };
            let at = NodeId(index);
            if reads_a_name(probe, at)
                && let Some(symbol) = node.symbol
            {
                result.mentions.entry(symbol.0).or_default().push(at);
            }
        }
        result
    }

    /// Permission to omit only: every use is a direct call in the declaring
    /// invocation, after an unconditional declaration. Escaped readers, calls
    /// from another body, and re-entered scopes retain their readiness check.
    pub(super) fn ready_after(
        &self,
        probe: &FuncBuilder,
        reader: NodeId,
        declaration: NodeId,
    ) -> bool {
        let Some(owner) = unconditional_owner(probe, declaration) else {
            return false;
        };
        let binding = match probe.kind_of(reader) {
            Some(syntax::FUNCTION_DECLARATION) => reader,
            Some(syntax::ARROW_FUNCTION | syntax::FUNCTION_EXPRESSION) => {
                let Some(binding) = syntax_parent(probe, reader) else {
                    return false;
                };
                if probe.kind_of(binding) != Some(syntax::VARIABLE_DECLARATION)
                    || the_function_of(probe, binding) != reader
                {
                    return false;
                }
                binding
            }
            _ => return false,
        };
        if execution_owner(probe, binding) != Some(owner) {
            return false;
        }
        let Some(name) = probe.children(binding).first().copied() else {
            return false;
        };
        let Some(symbol) = probe.node(name).symbol else {
            return false;
        };
        let initialized = probe.node(declaration).origin.location;
        self.mentions.get(&symbol.0).is_some_and(|uses| {
            uses.iter().all(|at| {
                if *at == name {
                    return true;
                }
                let called = probe.node(*at).origin.location;
                probe.is_callee(*at)
                    && execution_owner(probe, *at) == Some(owner)
                    && called.file == initialized.file
                    && called.span.start > initialized.span.end
            })
        })
    }
}

fn cells_proven_ready(
    probe: &FuncBuilder,
    closures: &[ClosureInfo],
    candidates: &FxHashSet<u32>,
    readers: &PrivateReaders,
) -> FxHashSet<u32> {
    candidates
        .iter()
        .copied()
        .filter(|symbol| {
            let Some(record) = probe.snapshot.symbols.get(*symbol as usize) else {
                return false;
            };
            let [declaration] = record.declarations.as_slice() else {
                return false;
            };
            closures
                .iter()
                .filter(|closure| {
                    closure.refusal.is_none()
                        && closure
                            .captures
                            .iter()
                            .any(|capture| capture.symbol == *symbol)
                })
                .all(|closure| readers.ready_after(probe, closure.node, *declaration))
        })
        .collect()
}

/// A local cell whose declarations supply no initial value.
pub(super) fn local_without_initializer(probe: &FuncBuilder, symbol: u32) -> Option<NodeId> {
    let (first, rest) = probe
        .snapshot
        .symbols
        .get(symbol as usize)?
        .declarations
        .split_first()?;
    let [Some(name), _, _, None] = probe.child_slots::<4>(*first)? else {
        return None;
    };
    (execution_owner(probe, *first).is_some()
        && std::iter::once(first).chain(rest).all(|&declaration| {
            probe.kind_of(declaration) == Some(syntax::VARIABLE_DECLARATION)
                && matches!(
                    probe.variable_kind(declaration),
                    Some(VariableKind::Let | VariableKind::Var)
                )
                && matches!(probe.child_slots::<4>(declaration), Some([_, _, _, None]))
                && !probe
                    .ancestor(declaration, syntax::VARIABLE_DECLARATION_LIST)
                    .and_then(|list| probe.syntactic_parent(list))
                    .is_some_and(|parent| {
                        matches!(
                            probe.kind_of(parent),
                            Some(syntax::FOR_IN_STATEMENT | syntax::FOR_OF_STATEMENT)
                        )
                    })
        }))
    .then_some(name)
}

/// A cell's plain slot is enough if the same source-order proof used for
/// module reads finds a store first, or every invocation of this private
/// reader is after an unconditional store in the declaring body.
fn analyze_cell_assignments(
    probe: &FuncBuilder,
    analysis: &mut Analysis,
    readers: &PrivateReaders,
) {
    for &symbol in probe.closures.boxed().iter() {
        let Some(name) = local_without_initializer(probe, symbol) else {
            continue;
        };
        let uses = probe.snapshot.mentions_of(SymbolId(symbol));
        let owner = execution_owner(probe, name);
        let stores: Vec<_> = uses
            .iter()
            .filter_map(|&at| {
                probe.assigned_value(at)?;
                let statement = probe.ancestor(at, syntax::EXPRESSION_STATEMENT)?;
                (unconditional_owner(probe, statement) == owner
                    && binding_stored_by(probe, statement) == Some(symbol))
                .then_some(statement)
            })
            .collect();

        for &at in uses {
            if !reads_a_name(probe, at)
                || !runtime_reference(probe, at)
                || probe.assigned_value(at).is_some()
                || probe.declares_its_name(at)
                || probe.discards_result(at)
                || probe.stored_before(at, symbol)
            {
                continue;
            }
            if let Some(reader) = execution_owner(probe, at)
                && stores
                    .iter()
                    .any(|&store| readers.ready_after(probe, reader, store))
            {
                continue;
            }
            analysis.unassigned_cells.insert(symbol, name);
            analysis.unassigned_cell_reads.insert((at, symbol));
        }
    }
}

#[derive(Debug, Clone)]
enum Event {
    Access(NodeId, u32),
    Initialize {
        symbol: u32,
        stores: bool,
    },
    /// A store that ends a binding's `undefined`, wherever its declaration is.
    Store(u32),
    /// A variable's initializer can name a closure before the variable has
    /// run. Such a mention is a usable value only after that binding is ready.
    Value {
        body: NodeId,
        binding: Option<u32>,
    },
    Call {
        bodies: Vec<NodeId>,
        unknown: bool,
        /// Whether the call is made whenever the body holding it runs, so a
        /// store its callee always makes has been made once it returns.
        certain: bool,
    },
    /// The end of a call's events: the walk's state from before it, whether
    /// a call may run any value and whether the call may not have been made.
    EndCall {
        unknown: bool,
        conditional: bool,
    },
}

struct Summaries<'a, 'b> {
    probe: &'a FuncBuilder<'b>,
    bindings: &'a FxHashMap<u32, Binding>,
    bodies: FxHashMap<NodeId, Rc<Vec<Event>>>,
    unknown: FxHashMap<NodeId, bool>,
    /// Per statement list, its first statement that can return or suspend
    /// ([`leaves_or_suspends`]), if any.
    leaving: std::cell::RefCell<FxHashMap<NodeId, Option<NodeId>>>,
}

impl Summaries<'_, '_> {
    fn provided_global(&self, at: NodeId) -> bool {
        self.probe.builtin_global_reference(at).is_some()
    }

    fn primitive(&self, at: NodeId) -> bool {
        matches!(
            self.probe.type_of(at),
            Some(
                HirType::Float { .. }
                    | HirType::Int { .. }
                    | HirType::Bool
                    | HirType::BigInt
                    | HirType::Void
                    | HirType::Managed(ManagedType::String)
            )
        )
    }

    /// The same provided representations lowering constructs. Promise executors,
    /// iterable inputs and foreign calls remain callable; allocation alone does
    /// not make every available program function a possible callback.
    fn runtime_operation(&self, at: NodeId, kind: Option<u16>) -> bool {
        if self.probe.gobject_intrinsic(at).is_some() {
            return true;
        }
        let arguments = self.probe.arguments_of(at);
        if kind == Some(syntax::NEW_EXPRESSION) {
            return match self.probe.type_of(at) {
                Some(HirType::Managed(
                    ManagedType::View(_) | ManagedType::Buffer | ManagedType::DataView,
                )) => arguments.iter().enumerate().all(|(index, arg)| {
                    self.primitive(*arg)
                        || (index == 0
                            && matches!(
                                self.probe.type_of(*arg),
                                Some(HirType::Managed(ManagedType::Buffer | ManagedType::View(_)))
                            ))
                }),
                Some(HirType::Managed(ManagedType::Date)) => {
                    arguments.iter().all(|arg| self.primitive(*arg))
                }
                Some(HirType::Managed(ManagedType::Map(..) | ManagedType::Set(_))) => {
                    arguments.is_empty()
                }
                _ => false,
            };
        }
        let Some(site) = self.probe.call_site(at) else {
            return false;
        };
        let callee = site.callee;
        // Only a provided global: a local parameter or declaration with the
        // same spelling is a program callee and may invoke a stored callback.
        if !self.provided_global(callee)
            || self
                .probe
                .snapshot
                .call_targets
                .get(&at)
                .and_then(|target| target.callee)
                .is_some()
        {
            return false;
        }
        self.probe
            .builtin_global_reference(callee)
            .and_then(|global| super::primitive_builtin(&global.name))
            .is_some_and(|builtin| {
                builtin == PrimitiveBuiltin::Boolean
                    || arguments.iter().all(|arg| self.primitive(*arg))
            })
    }

    fn body(&mut self, body: NodeId) -> Rc<Vec<Event>> {
        if let Some(events) = self.bodies.get(&body) {
            return events.clone();
        }
        let mut events = Vec::new();
        if self.probe.kind_of(body).is_some_and(declares_a_class) {
            // Instance methods are available before any initializer executes.
            for member in self.probe.children(body) {
                if implemented_member(self.probe, member) && !self.is_static(member) {
                    events.push(Event::Value {
                        body: member,
                        binding: None,
                    });
                }
            }
            for child in children_in_the_body_of(self.probe, body) {
                self.tree(child, &mut events);
            }
            if the_constructor_declared_by(self.probe, body).is_none()
                && let Some(base) = declared_base_class(self.probe.snapshot, self.probe, body)
            {
                events.push(Event::Call {
                    bodies: self.declared_bodies(SymbolId(base)),
                    unknown: false,
                    certain: true,
                });
            }
        } else {
            for child in children_that_run(self.probe, body) {
                self.tree(child, &mut events);
            }
        }
        let events = Rc::new(events);
        self.bodies.insert(body, events.clone());
        events
    }

    fn is_static(&self, at: NodeId) -> bool {
        is_static_member(self.probe.snapshot, at)
            || self.probe.kind_of(at) == Some(syntax::CLASS_STATIC_BLOCK)
    }

    fn has_unknown_call(&mut self, root: NodeId) -> bool {
        if let Some(known) = self.unknown.get(&root) {
            return *known;
        }
        let mut visited = FxHashSet::default();
        let mut pending = vec![root];
        while let Some(body) = pending.pop() {
            if !visited.insert(body) {
                continue;
            }
            if let Some(known) = self.unknown.get(&body) {
                if *known {
                    self.unknown.insert(root, true);
                    return true;
                }
                continue;
            }
            for event in self.body(body).iter() {
                if let Event::Call {
                    bodies, unknown, ..
                } = event
                {
                    if *unknown {
                        self.unknown.insert(root, true);
                        return true;
                    }
                    pending.extend(bodies.iter().copied());
                }
            }
        }
        self.unknown.insert(root, false);
        false
    }

    fn declared_bodies(&self, symbol: SymbolId) -> Vec<NodeId> {
        self.probe
            .snapshot
            .symbols
            .get(self.probe.denoted_symbol(symbol).0 as usize)
            .into_iter()
            .flat_map(|record| &record.declarations)
            .map(|at| {
                self.probe
                    .implementation_of(the_function_of(self.probe, *at))
            })
            .filter(|at| {
                names_a_body(self.probe.kind_of(*at))
                    || self.probe.kind_of(*at).is_some_and(declares_a_class)
            })
            .collect()
    }

    /// The events of a declaration's initializer, and whether it has one.
    fn initializer(&self, declaration: NodeId, into: &mut Vec<Event>) -> bool {
        let children = self.probe.children(declaration);
        if let Some(name) = children.first().copied()
            && let Some(initializer) =
                declaration_initializer(&children, name, |at| self.probe.kind_of(at))
        {
            self.tree(initializer, into);
            return true;
        }
        false
    }

    /// The module binding a statement stores whenever the body holding it
    /// runs: `x = value;` in the module's own list, or at the top of a
    /// function's body ([`runs_whenever_its_body_does`]).
    fn unconditional_store(&self, statement: NodeId) -> Option<u32> {
        let symbol = binding_stored_by(self.probe, statement)?;
        (self
            .bindings
            .get(&symbol)
            .is_some_and(Binding::starts_undefined)
            && self.runs_whenever_its_body_does(statement))
        .then_some(symbol)
    }

    /// Whether `at` runs whenever the body holding it runs, or the module's own
    /// list does: not in a branch, a loop, a `try`, a default, the right of a
    /// short-circuiting operator or past an optional link, and in a statement of
    /// that list with no `return`, `await` or `yield` in it or before it. A
    /// generator's body runs nothing when it is called.
    fn runs_whenever_its_body_does(&self, at: NodeId) -> bool {
        let probe = self.probe;
        let mut child = at;
        loop {
            let Some(parent) = probe.syntactic_parent(child) else {
                return false;
            };
            let kind = probe.kind_of(parent);
            let first = probe.children(parent).first() == Some(&child);
            match kind {
                Some(syntax::SOURCE_FILE) => return self.runs_with_its_list(parent, child),
                Some(syntax::BLOCK) => {
                    let Some(body) = probe.syntactic_parent(parent) else {
                        return false;
                    };
                    let body_kind = probe.kind_of(body);
                    return (names_a_body(body_kind) || body_kind == Some(syntax::CONSTRUCTOR))
                        && !probe
                            .children(body)
                            .iter()
                            .any(|part| probe.kind_of(*part) == Some(syntax::ASTERISK_TOKEN))
                        && self.runs_with_its_list(parent, child);
                }
                // An arrow's expression body runs whenever the arrow does.
                Some(syntax::ARROW_FUNCTION) => {
                    return probe.children(parent).last() == Some(&child)
                        && !leaves_or_suspends(probe, child);
                }
                Some(
                    syntax::IF_STATEMENT
                    | syntax::DO_STATEMENT
                    | syntax::WHILE_STATEMENT
                    | syntax::FOR_STATEMENT
                    | syntax::FOR_IN_STATEMENT
                    | syntax::FOR_OF_STATEMENT
                    | syntax::TRY_STATEMENT
                    | syntax::SWITCH_STATEMENT
                    | syntax::CASE_BLOCK
                    | syntax::CASE_CLAUSE
                    | syntax::DEFAULT_CLAUSE
                    | syntax::LABELED_STATEMENT
                    | syntax::CATCH_CLAUSE
                    | syntax::PARAMETER
                    | syntax::BINDING_ELEMENT
                    | syntax::CLASS_STATIC_BLOCK
                    | syntax::PROPERTY_DECLARATION
                    | syntax::CONSTRUCTOR,
                ) => return false,
                Some(kind) if names_a_body(Some(kind)) || declares_a_class(kind) => return false,
                Some(syntax::CONDITIONAL_EXPRESSION) if !first => return false,
                Some(syntax::BINARY_EXPRESSION)
                    if !first
                        && probe.children(parent).get(1).is_some_and(|operator| {
                            matches!(
                                probe.kind_of(*operator),
                                Some(
                                    syntax::AMPERSAND_AMPERSAND_TOKEN
                                        | syntax::BAR_BAR_TOKEN
                                        | syntax::QUESTION_QUESTION_TOKEN
                                        | syntax::AMPERSAND_AMPERSAND_EQUALS_TOKEN
                                        | syntax::BAR_BAR_EQUALS_TOKEN
                                        | syntax::QUESTION_QUESTION_EQUALS_TOKEN
                                )
                            )
                        }) =>
                {
                    return false;
                }
                Some(
                    syntax::PROPERTY_ACCESS_EXPRESSION
                    | syntax::ELEMENT_ACCESS_EXPRESSION
                    | syntax::CALL_EXPRESSION,
                ) if !first
                    && probe
                        .children(parent)
                        .iter()
                        .any(|part| probe.kind_of(*part) == Some(syntax::QUESTION_DOT_TOKEN)) =>
                {
                    return false;
                }
                _ => child = parent,
            }
        }
    }

    /// Whether `statement` of `list` runs whenever the list does: nothing in it
    /// or before it can return or suspend. A module's own list has no caller to
    /// return to: what comes after one of its statements runs after it.
    fn runs_with_its_list(&self, list: NodeId, statement: NodeId) -> bool {
        if self.probe.kind_of(list) == Some(syntax::SOURCE_FILE) {
            return true;
        }
        let leaving = *self.leaving.borrow_mut().entry(list).or_insert_with(|| {
            self.probe
                .children(list)
                .into_iter()
                .find(|at| leaves_or_suspends(self.probe, *at))
        });
        leaving.is_none_or(|leaving| {
            let start = |at: NodeId| self.probe.node(at).origin.location.span.start;
            start(statement) < start(leaving)
        })
    }

    fn initialize_name(&self, name: NodeId, writer: Option<NodeId>, into: &mut Vec<Event>) {
        if let Some(symbol) = self.probe.node(name).symbol
            && let Some(binding) = self.bindings.get(&symbol.0)
        {
            let stores = binding.starts_undefined()
                && writer.is_some_and(|at| self.runs_whenever_its_body_does(at));
            into.push(Event::Initialize {
                symbol: symbol.0,
                stores,
            });
        }
    }

    fn pattern(&self, pattern: NodeId, writer: Option<NodeId>, into: &mut Vec<Event>) {
        if self.probe.kind_of(pattern) == Some(syntax::IDENTIFIER) {
            self.initialize_name(pattern, writer, into);
            return;
        }
        for element in self.probe.children(pattern) {
            let Some((property, binding, default)) =
                super::binding_element_parts(self.probe, element)
            else {
                continue;
            };
            if self.probe.kind_of(property) == Some(syntax::COMPUTED_PROPERTY_NAME) {
                self.tree(property, into);
            }
            if let Some(default) = default {
                self.tree(default, into);
            }
            self.pattern(binding, writer, into);
        }
    }

    fn inner_class_binding(&self, at: NodeId, declaration: NodeId) -> bool {
        inner_class_binding(self.probe, at, declaration)
    }

    fn class_definition(&self, at: NodeId, into: &mut Vec<Event>) {
        let children = self.probe.children(at);
        for child in &children {
            if self.probe.kind_of(*child) == Some(syntax::HERITAGE_CLAUSE) {
                self.tree(*child, into);
            }
        }
        for member in &children {
            for child in self.probe.children(*member) {
                if self.probe.kind_of(child) == Some(syntax::COMPUTED_PROPERTY_NAME) {
                    self.tree(child, into);
                }
            }
        }
        for member in &children {
            if self.is_static(*member) && !implemented_member(self.probe, *member) {
                if self.probe.kind_of(*member) == Some(syntax::PROPERTY_DECLARATION) {
                    self.initializer(*member, into);
                } else {
                    self.tree(*member, into);
                }
            }
        }
        if let Some(name) = children
            .into_iter()
            .find(|at| self.probe.kind_of(*at) == Some(syntax::IDENTIFIER))
        {
            self.initialize_name(name, None, into);
        }
    }

    /// Reading a method produces a function value. Defining a class alone does
    /// not hand its methods to a caller. A class evaluated as a value can expose
    /// its construction and static methods, while `C.prototype` and `new C()`
    /// resolve their own operation without exposing those function values.
    fn function_values(&self, at: NodeId, symbol: SymbolId, into: &mut Vec<Event>) {
        let binding = self.bindings.get(&symbol.0).and_then(|binding| {
            (!self.inner_class_binding(at, binding.declaration)).then_some(symbol.0)
        });
        for body in self.declared_bodies(symbol) {
            if names_a_body(self.probe.kind_of(body)) {
                into.push(Event::Value { body, binding });
            } else if self.probe.kind_of(body).is_some_and(declares_a_class) {
                self.class_value(at, body, binding, into);
            }
        }
    }

    fn class_value(&self, at: NodeId, body: NodeId, binding: Option<u32>, into: &mut Vec<Event>) {
        if self.probe.node(at).parent.is_some_and(|parent| {
            matches!(
                self.probe.kind_of(parent),
                Some(
                    syntax::PROPERTY_ACCESS_EXPRESSION
                        | syntax::ELEMENT_ACCESS_EXPRESSION
                        | syntax::NEW_EXPRESSION
                )
            ) && self.probe.children(parent).first() == Some(&at)
        }) || self.class_is_reflected(at)
        {
            return;
        }
        into.push(Event::Value { body, binding });
        for member in self.probe.children(body) {
            if implemented_member(self.probe, member) && self.is_static(member) {
                into.push(Event::Value {
                    body: member,
                    binding,
                });
            }
        }
    }

    /// The existing fixed-layout reflection boundary cannot produce a usable
    /// constructor or static method value: lowering refuses that operation and
    /// its result's readers. Do not invent a callable escape through it. Keep
    /// the call unknown, since its other arguments are still evaluated and can
    /// run code. Prototype creation is excluded because its supported forms
    /// can expose inherited methods.
    fn class_is_reflected(&self, at: NodeId) -> bool {
        let Some(call) = self.probe.operand_parent(at) else {
            return false;
        };
        let Some(site) = self.probe.call_site(call) else {
            return false;
        };
        if site.arguments(self.probe).first() != Some(&at) {
            return false;
        }
        let callee = site.callee;
        let Some((object, member)) = self.probe.member_access(callee) else {
            return false;
        };
        self.probe
            .builtin_global_reference(object)
            .is_some_and(|global| global.name == "Object")
            && !matches!(member.as_str(), "create" | "prototype")
            && FuncBuilder::reflection_of_a_layout("Object", &member).is_some()
    }

    fn static_this(&self, at: NodeId) -> Option<NodeId> {
        let owner =
            std::iter::successors(self.probe.node(at).parent, |at| self.probe.node(*at).parent)
                .find(|at| {
                    self.probe.kind_of(*at).is_some_and(|kind| {
                        binds_its_own_this(kind)
                            || matches!(
                                kind,
                                syntax::PROPERTY_DECLARATION | syntax::CLASS_STATIC_BLOCK
                            )
                    })
                })?;
        self.is_static(owner)
            .then(|| self.probe.enclosing_class(owner))
            .flatten()
    }

    fn call(&self, at: NodeId, kind: Option<u16>, into: &mut Vec<Event>) {
        if self.probe.invocation(at).is_some() || self.probe.reads_an_accessor(at) {
            let mut bodies = raising_callees_of(self.probe.snapshot, self.probe, at);
            if kind == Some(syntax::NEW_EXPRESSION) {
                // An explicit constructor's class also owns instance fields.
                for body in &mut bodies {
                    if self.probe.kind_of(*body) == Some(syntax::CONSTRUCTOR)
                        && let Some(class) = self.probe.enclosing_class(*body)
                    {
                        *body = class;
                    }
                }
                if bodies.is_empty()
                    && let Some(symbol) = self
                        .probe
                        .children(at)
                        .first()
                        .and_then(|callee| self.probe.node(*callee).symbol)
                {
                    bodies = self.declared_bodies(symbol);
                }
            }
            let unknown = (bodies.is_empty()
                || bodies.iter().any(|body| {
                    !self.probe.has_a_body(*body)
                        && !self.probe.kind_of(*body).is_some_and(declares_a_class)
                })
                || super::a_value_held_call(self.probe.snapshot, self.probe, at))
                && !self.runtime_operation(at, kind);
            // A value's signature may happen to name another initializer with
            // the same type. It does not establish that value's identity.
            if self.probe.call_site(at).is_some()
                && super::a_value_held_call(self.probe.snapshot, self.probe, at)
            {
                bodies.clear();
            }
            bodies.retain(|body| {
                self.probe.has_a_body(*body)
                    || self.probe.kind_of(*body).is_some_and(declares_a_class)
            });
            let certain = matches!(bodies.as_slice(), [body]
            if self.probe.kind_of(*body) == Some(syntax::FUNCTION_DECLARATION)
                && !self.probe.children(*body).iter().any(|part| {
                    self.probe.kind_of(*part) == Some(syntax::ASYNC_KEYWORD)
                }))
                && !self.probe.optional_chain_link(at).1
                && self.runs_whenever_its_body_does(at);
            into.push(Event::Call {
                bodies,
                unknown,
                certain,
            });
        }
    }

    fn declaration(&self, at: NodeId, into: &mut Vec<Event>) {
        let Some(name) = self.probe.children(at).first().copied() else {
            return;
        };
        // `var x;` assigns nothing: the name holds `undefined` until a
        // store, after its declaration as before it. A `let` or `const`
        // is ready at its declaration whatever it holds.
        let declares_a_var = self
            .probe
            .node(name)
            .symbol
            .and_then(|symbol| self.bindings.get(&symbol.0))
            .is_some_and(|binding| !binding.lexical);
        let stores = self.initializer(at, into);
        if stores || !declares_a_var {
            self.pattern(name, stores.then_some(at), into);
        }
    }

    fn tree(&self, at: NodeId, into: &mut Vec<Event>) {
        let kind = self.probe.kind_of(at);
        if kind.is_some_and(syntax::is_type_node) {
            return;
        }
        match kind {
            Some(
                syntax::FUNCTION_DECLARATION
                | syntax::INTERFACE_DECLARATION
                | syntax::TYPE_ALIAS_DECLARATION
                | syntax::IMPORT_DECLARATION,
            ) => return,
            Some(syntax::ARROW_FUNCTION | syntax::FUNCTION_EXPRESSION) => {
                into.push(Event::Value {
                    body: at,
                    binding: None,
                });
                return;
            }
            Some(syntax::METHOD_DECLARATION | syntax::GET_ACCESSOR | syntax::SET_ACCESSOR) => {
                // Object literals create callable members, including accessors.
                for child in self.probe.children(at) {
                    if self.probe.kind_of(child) == Some(syntax::COMPUTED_PROPERTY_NAME) {
                        self.tree(child, into);
                    }
                }
                into.push(Event::Value {
                    body: at,
                    binding: None,
                });
                return;
            }
            Some(syntax::VARIABLE_DECLARATION) => {
                self.declaration(at, into);
                return;
            }
            Some(syntax::PARAMETER) => {
                self.initializer(at, into);
                return;
            }
            Some(kind) if declares_a_class(kind) => {
                self.class_definition(at, into);
                return;
            }
            Some(syntax::IDENTIFIER) if reads_a_name(self.probe, at) => {
                if let Some(symbol) = self.probe.node(at).symbol {
                    let symbol = self.probe.denoted_symbol(symbol);
                    if let Some(binding) = self.bindings.get(&symbol.0)
                        && !self.inner_class_binding(at, binding.declaration)
                    {
                        into.push(Event::Access(at, symbol.0));
                    }
                    self.function_values(at, symbol, into);
                }
                return;
            }
            Some(syntax::THIS_KEYWORD) => {
                if let Some(class) = self.static_this(at) {
                    self.class_value(at, class, None, into);
                }
                return;
            }
            _ => {}
        }
        for child in children_that_run(self.probe, at) {
            self.tree(child, into);
        }
        if suspends_the_module(self.probe, at, kind) {
            // Other code runs before evaluation goes on: a timer, a reaction, a
            // module waiting beside this one. It reaches any function this
            // module has handed out, before the bindings further down exist.
            into.push(Event::Call {
                bodies: Vec::new(),
                unknown: true,
                certain: false,
            });
        }
        if matches!(
            kind,
            Some(syntax::PROPERTY_ACCESS_EXPRESSION | syntax::ELEMENT_ACCESS_EXPRESSION)
        ) && !self.probe.reads_an_accessor(at)
            && let Some(symbol) = self
                .probe
                .children(at)
                .last()
                .and_then(|member| self.probe.access_member_symbol(at, *member))
        {
            self.function_values(at, self.probe.denoted_symbol(symbol), into);
        }
        self.call(at, kind, into);
        if let Some(symbol) = self.unconditional_store(at) {
            into.push(Event::Store(symbol));
        }
    }
}

fn module_bindings(probe: &FuncBuilder) -> FxHashMap<u32, Binding> {
    let mut bindings = FxHashMap::default();
    for (module, record) in probe.snapshot.modules.iter().enumerate() {
        // An unconditional block at module scope runs once, like the root's
        // own statement list. Do not descend into loops, functions or branches:
        // a re-entered scope needs fresh binding state on each entry.
        let mut statements = probe.children(record.root);
        while let Some(statement) = statements.pop() {
            if probe.kind_of(statement) == Some(syntax::BLOCK) {
                statements.extend(probe.children(statement));
                continue;
            }
            if probe.kind_of(statement) == Some(syntax::VARIABLE_STATEMENT) {
                for list in probe.children(statement) {
                    if probe.kind_of(list) != Some(syntax::VARIABLE_DECLARATION_LIST) {
                        continue;
                    }
                    let kind = VariableKind::from_flags(probe.node(list).flags);
                    for declaration in probe.children(list) {
                        let Some(pattern) = probe.children(declaration).first().copied() else {
                            continue;
                        };
                        let mut names = Vec::new();
                        if probe.kind_of(pattern) == Some(syntax::IDENTIFIER) {
                            names.push(pattern);
                        } else {
                            probe.pattern_names(pattern, &mut names);
                        }
                        let stores =
                            declaration_initializer(&probe.children(declaration), pattern, |at| {
                                probe.kind_of(at)
                            })
                            .is_some();
                        for name in names {
                            if let Some(symbol) = probe.node(name).symbol {
                                bindings.entry(symbol.0).or_insert(Binding {
                                    module,
                                    declaration,
                                    name,
                                    lexical: matches!(
                                        kind,
                                        VariableKind::Let | VariableKind::Const
                                    ),
                                    stores,
                                });
                            }
                        }
                    }
                }
            } else if probe.kind_of(statement) == Some(syntax::CLASS_DECLARATION)
                && let Some(name) = probe
                    .children(statement)
                    .into_iter()
                    .find(|at| probe.kind_of(*at) == Some(syntax::IDENTIFIER))
                && let Some(symbol) = probe.node(name).symbol
            {
                bindings.insert(
                    symbol.0,
                    Binding {
                        module,
                        declaration: statement,
                        name,
                        lexical: true,
                        stores: true,
                    },
                );
            }
        }
    }
    bindings
}

/// Whether `at` can leave the body it is in, or suspend it, so that a
/// statement after it may not run when a call of the body returns. A nested
/// body's own `return`, `await` and `yield` are its own.
fn leaves_or_suspends(probe: &FuncBuilder, at: NodeId) -> bool {
    let kind = probe.kind_of(at);
    if matches!(
        kind,
        Some(syntax::RETURN_STATEMENT | syntax::AWAIT_EXPRESSION | syntax::YIELD_EXPRESSION)
    ) {
        return true;
    }
    if names_a_body(kind) || kind == Some(syntax::CONSTRUCTOR) || kind.is_some_and(declares_a_class)
    {
        return false;
    }
    probe
        .children(at)
        .into_iter()
        .any(|child| leaves_or_suspends(probe, child))
}

/// An `await` module evaluation itself stops at, or the first step of a
/// `for await`.
fn suspends_the_module(probe: &FuncBuilder, at: NodeId, kind: Option<u16>) -> bool {
    let awaits = kind == Some(syntax::AWAIT_EXPRESSION)
        || for_each_parts(probe, at).is_some_and(|(awaiting, _)| awaiting);
    awaits && execution_owner(probe, at).is_none()
}

/// One traversal per module frontier, with cached bodies and bounded worklists.
/// A frontier ends at each binding, including each element of a pattern.
pub(super) fn analyze(
    snapshot: &super::LoweringSnapshot<'_>,
    probe: &FuncBuilder,
    closures: &[ClosureInfo],
    readers: &PrivateReaders,
) -> Analysis {
    let mut analysis = Analysis {
        bindings: module_bindings(probe),
        cyclic: evaluation_order(snapshot, &[])
            .1
            .into_iter()
            .flatten()
            .collect(),
        ..Analysis::default()
    };
    analysis.captured_cells(probe, closures, readers);
    analysis.direct_lexical_accesses(probe);
    analyze_cell_assignments(probe, &mut analysis, readers);
    let bindings = analysis.bindings.clone();
    let mut summaries = Summaries {
        probe,
        bindings: &bindings,
        bodies: FxHashMap::default(),
        unknown: FxHashMap::default(),
        leaving: std::cell::RefCell::default(),
    };
    // The bindings module evaluation has stored, each by its own module's.
    let mut stored = FxHashSet::default();
    let startup_positions = super::module_evaluation::cyclic_startup_positions(snapshot);
    for (module, record) in snapshot.modules.iter().enumerate() {
        evaluate_module(
            &mut analysis,
            &mut summaries,
            module,
            record.root,
            &mut stored,
            startup_positions.as_deref(),
        );
    }
    analysis.never_stored = bindings
        .iter()
        .filter_map(|(symbol, binding)| {
            (binding.starts_undefined() && !stored.contains(symbol)).then_some(*symbol)
        })
        .collect();
    preserve_synthesized_throws(snapshot, probe, &mut analysis);
    analysis
}

/// Whether code outside `module`'s own evaluation can name its bindings while
/// that is stopped at an `await`: its importers in a cycle do.
fn seen_unfinished(probe: &FuncBuilder, module: usize) -> bool {
    probe
        .snapshot
        .async_modules()
        .is_some_and(|graph| graph.seen_unfinished(module))
}

fn evaluate_module(
    analysis: &mut Analysis,
    summaries: &mut Summaries<'_, '_>,
    module: usize,
    root: NodeId,
    stored: &mut FxHashSet<u32>,
    startup_positions: Option<&[usize]>,
) {
    let probe = summaries.probe;
    let bindings = summaries.bindings;
    let mut ready = FxHashSet::default();
    let mut values = FxHashSet::default();
    let mut visited = FxHashSet::default();
    let mut unknown = false;
    // Whether the events walked now may not run: a call in a branch, or
    // a body reached through a value. Its stores do not count.
    let mut conditional = false;
    for statement in probe.children(root) {
        let mut events = Vec::new();
        summaries.tree(statement, &mut events);
        let mut pending: Vec<Event> = events.into_iter().rev().collect();
        while let Some(event) = pending.pop() {
            match event {
                Event::Access(at, symbol) => {
                    let declaring = bindings[&symbol].module;
                    if declaring == module {
                        observe_module_access(
                            analysis,
                            probe,
                            at,
                            symbol,
                            ready.contains(&symbol),
                            stored.contains(&symbol),
                        );
                    } else if startup_positions
                        .is_some_and(|positions| positions[module] < positions[declaring])
                        || seen_unfinished(probe, declaring)
                    {
                        // A hoisted function is already callable, even if a
                        // binding its body uses has yet to initialize.
                        observe_module_access(analysis, probe, at, symbol, false, false);
                    }
                }
                Event::Store(symbol) => {
                    if !conditional && bindings[&symbol].module == module {
                        stored.insert(symbol);
                    }
                }
                Event::Initialize {
                    symbol,
                    stores: writes,
                } => {
                    let binding = bindings[&symbol];
                    if binding.module == module {
                        if writes && !conditional {
                            stored.insert(symbol);
                        }
                        ready.insert(symbol);
                        visited.clear();
                        unknown = false;
                    }
                }
                Event::Value { body, binding } => {
                    let exists = binding.is_none_or(|symbol| {
                        bindings[&symbol].module != module || ready.contains(&symbol)
                    });
                    if exists && values.insert(body) && unknown && visited.insert((body, true)) {
                        pending.push(Event::EndCall {
                            unknown,
                            conditional,
                        });
                        conditional = true;
                        pending.extend(summaries.body(body).iter().rev().cloned());
                    }
                }
                Event::Call {
                    bodies,
                    unknown: through_value,
                    certain,
                } => {
                    let mut targets = bodies;
                    let may_call_values = through_value
                        || targets.iter().any(|body| summaries.has_unknown_call(*body));
                    pending.push(Event::EndCall {
                        unknown,
                        conditional,
                    });
                    conditional |= !certain || may_call_values;
                    if may_call_values {
                        unknown = true;
                        targets.extend(values.iter().copied());
                    }
                    for body in targets {
                        if visited.insert((body, conditional)) {
                            pending.extend(summaries.body(body).iter().rev().cloned());
                        }
                    }
                }
                Event::EndCall {
                    unknown: was_unknown,
                    conditional: was_conditional,
                } => {
                    unknown = was_unknown;
                    conditional = was_conditional;
                }
            }
        }
    }
}

fn observe_module_access(
    analysis: &mut Analysis,
    probe: &FuncBuilder,
    at: NodeId,
    symbol: u32,
    ready: bool,
    stored: bool,
) {
    let binding = analysis.bindings[&symbol];
    if !ready {
        analysis.early.insert(symbol);
        if binding.lexical {
            analysis.guard(probe, at, symbol);
        }
    }
    if binding.starts_undefined() && !stored && probe.assigned_value(at).is_none() {
        analysis.unassigned_reads.insert((at, symbol));
        analysis.read_unassigned.insert(symbol);
    }
}

/// The binding a plain assignment statement writes after its RHS completes.
pub(super) fn binding_stored_by(probe: &FuncBuilder, statement: NodeId) -> Option<u32> {
    if probe.kind_of(statement) != Some(syntax::EXPRESSION_STATEMENT) {
        return None;
    }
    let expression = probe.through_parentheses(*probe.children(statement).first()?);
    let (symbol, source) = plain_binding_assignment(probe, expression)?;
    (identifier_binding(probe, source) != Some(symbol)).then_some(symbol)
}

/// The read that an assignment to the same binding leaves in the slot.
pub(super) fn self_assignment_source(probe: &FuncBuilder, expression: NodeId) -> Option<NodeId> {
    let (symbol, source) = plain_binding_assignment(probe, expression)?;
    (identifier_binding(probe, source) == Some(symbol)).then_some(source)
}

fn plain_binding_assignment(probe: &FuncBuilder, expression: NodeId) -> Option<(u32, NodeId)> {
    if probe.kind_of(expression) != Some(syntax::BINARY_EXPRESSION) {
        return None;
    }
    let [target, operator, source] = probe.children(expression)[..] else {
        return None;
    };
    if probe.kind_of(operator) != Some(syntax::EQUALS_TOKEN) {
        return None;
    }
    let symbol = identifier_binding(probe, probe.through_parentheses(target))?;
    Some((symbol, probe.through_parentheses(source)))
}

fn identifier_binding(probe: &FuncBuilder, at: NodeId) -> Option<u32> {
    if probe.kind_of(at) != Some(syntax::IDENTIFIER) {
        return None;
    }
    Some(probe.denoted_symbol(probe.node(at).symbol?).0)
}

/// Source assertions synthesize throws without a `THROW_STATEMENT`, and so do a
/// read of a name no scope declares, `+` of a bigint and a dereferenced getter
/// read the checker narrowed past an absence. Keep their effect at each
/// enclosing expression so all existing folding and synchronous-call decisions
/// use the same licence as lowering.
fn preserve_synthesized_throws(
    snapshot: &SemanticSnapshot,
    probe: &FuncBuilder,
    analysis: &mut Analysis,
) {
    for (index, node) in snapshot.nodes.iter().enumerate() {
        let nts_semantic_schema::NodeKind::Syntax(kind) = node.kind else {
            continue;
        };
        let Ok(index) = u32::try_from(index) else {
            continue;
        };
        let at = NodeId(index);
        let throws = match kind {
            syntax::AS_EXPRESSION | syntax::NON_NULL_EXPRESSION => {
                super::assertions::can_throw(probe, at)
            }
            syntax::CALL_EXPRESSION => {
                !probe.is_optional_call(at)
                    && probe.call_site(at).is_some_and(|site| {
                        analysis.unassigned_callback(probe, site.callee).is_some()
                            || probe.may_be_a_missing_entry(site.callee)
                    })
            }
            syntax::FOR_OF_STATEMENT | syntax::SPREAD_ELEMENT => {
                nts_semantic_schema::walk::child(snapshot, at, "expression")
                    .is_some_and(|walked| probe.may_be_a_missing_entry(walked))
            }
            syntax::PREFIX_UNARY_EXPRESSION => probe.plus_of_a_bigint(at),
            syntax::IDENTIFIER => super::snapshot_queries::unresolved_reference(probe, at),
            syntax::PROPERTY_ACCESS_EXPRESSION | syntax::ELEMENT_ACCESS_EXPRESSION => {
                super::assertions::getter_read_can_throw(probe, at)
                    || super::access::can_throw(probe, at)
            }
            _ => false,
        };
        if throws {
            analysis.preserve_effect(probe, at);
        }
    }
}
