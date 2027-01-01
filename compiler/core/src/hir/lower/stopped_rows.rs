//! Classes that reach an interface with a method no call through it can run.
//!
//! An interface's table is filled all or none: a class whose method the slot
//! cannot carry leaves the interface with no slots, and a call through it is
//! refused, or runs the one body declared under the interface's own name --
//! an object literal's. The second is a wrong answer for every other object:
//! the literal's `show` answered for a class whose own `show` this compiler
//! had refused.
//!
//! So a class that reaches the interface keeps its row, and the row stops by
//! name (`refused::guard_slots`):
//!
//! * a method whose own signature has no representation is refused wherever it
//!   is lowered ([`refuses`]), and its row says why;
//! * a method that compiles and that the slot cannot carry has a row only where
//!   a literal's method would answer for it ([`Stops::misfits`]). Anywhere else
//!   the call through the interface stays refused where it is written.
//!
//! A class that reaches no such interface changes nothing: its table and the
//! calls are what they would be without it.

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};

use nts_semantic_schema::PropertyRecord;

use super::access_family_flow::Bound;
use super::{
    Callee, Func, FuncBuilder, Hierarchy, HirType, ManagedType, MemberKey, NodeId, OpKind, Param,
    Program, RAISING_SUFFIX, TypeId, TypeKind, declares_a_class, elision_patterns, parameters_of,
    syntax,
};

/// How a class's method answers a slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Fit {
    /// The slot carries it.
    Carried,
    /// Its body is refused, so nothing carries it.
    Refused,
    /// It has a body, whose signature the slot cannot carry.
    Misfit,
}

/// A class's method, by the class declaring it, and the interface whose slot it
/// cannot fill.
type Row = (TypeId, TypeId, MemberKey);

/// The rows of one hierarchy that stop, as [`Hierarchy::stopped_rows`] keeps
/// them.
#[derive(Debug, Default)]
pub(super) struct Stops {
    misfits: BTreeSet<Row>,
}

impl Stops {
    pub(super) fn add(&mut self, rows: impl IntoIterator<Item = Row>) {
        self.misfits.extend(rows);
    }

    /// The name the row of `owner`'s `member` holds in place of its body's, if
    /// the slot cannot carry that body.
    pub(super) fn entry(
        &self,
        hierarchy: &Hierarchy,
        owner: TypeId,
        root: TypeId,
        member: &MemberKey,
    ) -> Option<String> {
        (!self.misfits.is_empty() && self.misfits.contains(&(owner, root, member.clone())))
            .then(|| entry_name(hierarchy, owner, root, member))
            .flatten()
    }

    /// Say why each of those entries has no function.
    pub(super) fn explain(&self, hierarchy: &Hierarchy, program: &mut Program) {
        for (owner, root, member) in &self.misfits {
            let (Some(entry), Some(face)) = (
                entry_name(hierarchy, *owner, *root, member),
                hierarchy.name.get(root),
            ) else {
                continue;
            };
            let reason = format!(
                "a call through `{face}` cannot pass its parameters or take its result as \
                 `{face}` declares them"
            );
            for suffix in ["", RAISING_SUFFIX] {
                program.uncompiled.push(crate::hir::Uncompiled::explanation(
                    format!("{entry}{suffix}"),
                    reason.clone(),
                ));
            }
        }
    }
}

fn entry_name(
    hierarchy: &Hierarchy,
    owner: TypeId,
    root: TypeId,
    member: &MemberKey,
) -> Option<String> {
    Some(format!(
        "{}#{}@{}",
        hierarchy.name.get(&owner)?,
        member.emitted_name(),
        hierarchy.name.get(&root)?
    ))
}

/// Declare each refused method a call names, from the first body in its slot
/// (`bodies`), and answer the parameters each took from there.
///
/// `declare_interface_methods` declares a slot's first method. One that
/// overrides it, was refused, and is overridden again has a table to be called
/// through and no function to say what the call passes.
pub(super) fn declare_called(
    program: &Program,
    hierarchy: &Hierarchy,
    bodies: &rustc_hash::FxHashMap<u32, usize>,
    declare: &mut Vec<Func>,
) -> BTreeMap<String, Vec<Param>> {
    let mut borrowed = BTreeMap::new();
    for (slot, declared, owner) in undeclared(program, hierarchy, declare) {
        if let Some(at) = bodies.get(&slot) {
            let shell = super::interfaces::declaration_shell(
                &program.funcs[*at],
                &declared,
                HirType::Managed(ManagedType::Object(owner)),
            );
            borrowed.insert(declared, shell.params.clone());
            declare.push(shell);
        }
    }
    borrowed
}

/// The refused overrides a call names as its method, with their slot and class.
fn undeclared(
    program: &Program,
    hierarchy: &Hierarchy,
    declared: &[Func],
) -> Vec<(u32, String, TypeId)> {
    let refused: BTreeSet<&str> = program
        .uncompiled
        .iter()
        .filter(|entry| entry.kind == crate::hir::UncompiledKind::RefusedBody)
        .map(|entry| entry.name.as_str())
        .collect();
    if refused.is_empty() {
        return Vec::new();
    }
    let mut called = BTreeMap::new();
    for value in program.funcs.iter().flat_map(|func| &func.values) {
        if let OpKind::Call {
            callee: Callee::Virtual { declared, slot, .. },
            ..
        } = &value.kind
            && refused.contains(declared.as_str())
        {
            called.insert(declared.as_str(), *slot);
        }
    }
    for func in program.funcs.iter().chain(declared) {
        called.remove(func.name.as_str());
    }
    called
        .into_iter()
        .filter_map(|(name, slot)| {
            let (owner, _) = name.split_once('#')?;
            let class = hierarchy
                .name
                .iter()
                .filter(|(_, known)| known.as_str() == owner)
                .map(|(class, _)| *class)
                .min()?;
            Some((slot, name.to_owned(), class))
        })
        .collect()
}

/// Give each call through a refused method what the method's slot takes.
///
/// A refused method that a subclass overrides is declared from the override,
/// which `borrowed` holds the parameters of: `show(l)` was refused for `l`, and
/// `show()` overrides it. A call passes what the refused method declares. The
/// override ignores an argument it has no parameter for, so the call leaves it
/// out, evaluated; the refused method's own row stops whatever it is given. An
/// argument the override would read as something else ends the program by name.
pub(super) fn fit_calls(program: &mut Program, borrowed: &BTreeMap<String, Vec<Param>>) {
    let reasons: BTreeMap<_, _> = program
        .uncompiled
        .iter()
        .filter(|entry| {
            entry.kind == crate::hir::UncompiledKind::RefusedBody
                && borrowed.contains_key(&entry.name)
        })
        .map(|entry| (entry.name.clone(), entry.reason.clone()))
        .collect();
    if reasons.is_empty() {
        return;
    }
    for func in &mut program.funcs {
        for block in 0..func.blocks.len() {
            for at in 0..func.blocks[block].ops.len() {
                let value = func.blocks[block].ops[at];
                let OpKind::Call {
                    callee: Callee::Virtual { declared, .. },
                    args,
                    ..
                } = &func.value(value).kind
                else {
                    continue;
                };
                let name = declared.strip_suffix(RAISING_SUFFIX).unwrap_or(declared);
                let Some(reason) = reasons.get(name) else {
                    continue;
                };
                let takes = &borrowed[name];
                if args.iter().zip(takes).skip(1).any(|(given, param)| {
                    !crate::hir::verify::compatible(&func.value(*given).ty, &param.ty)
                }) {
                    let message = format!("`{name}` was refused: {reason}");
                    crate::hir::refused::stop_at_call(func, block, at, message);
                    break;
                }
                if let OpKind::Call { args, .. } = &mut func.values[value.0 as usize].kind {
                    args.truncate(takes.len());
                }
            }
        }
    }
}

/// Which classes reach which interfaces, worked out once something asks.
#[derive(Default)]
pub(super) struct Reach(OnceCell<(Vec<TypeId>, Bound)>);

impl Reach {
    /// Whether an object of `class`, or of a class extending it, is ever held
    /// as `face` or as an interface that extends it.
    pub(super) fn arrives(
        &self,
        probe: &FuncBuilder<'_>,
        hierarchy: &Hierarchy,
        class: TypeId,
        face: TypeId,
    ) -> bool {
        let (owners, flow) = self.0.get_or_init(|| {
            let mut owners: Vec<_> = hierarchy
                .declares
                .keys()
                .chain(hierarchy.base.keys())
                .copied()
                .filter(|ty| !hierarchy.faces.contains(ty))
                .collect();
            owners.sort_unstable();
            owners.dedup();
            let flow = Bound::collect(probe, hierarchy, &owners, &BTreeMap::new());
            (owners, flow)
        });
        let faces: Vec<_> = hierarchy
            .faces
            .iter()
            .chain(hierarchy.face_instances.keys())
            .copied()
            .filter(|here| {
                let declared = hierarchy.face_instances.get(here).unwrap_or(here);
                *declared == face || hierarchy.descends_from(*declared, face)
            })
            .collect();
        owners
            .iter()
            .filter(|owner| hierarchy.ancestors(**owner).any(|above| above == class))
            .any(|owner| faces.iter().any(|face| flow.reaches(*owner, *face)))
    }
}

/// Whether lowering refuses this method for its signature: a parameter or a
/// result that has no representation (`FuncBuilder::lower_param_binding`,
/// `FuncBuilder::return_type_of`). A generic method or a method of a generic
/// class has one body per instantiation, and is not asked about.
pub(super) fn refuses(probe: &FuncBuilder<'_>, method: &PropertyRecord) -> bool {
    let Some(at) = method.declaration.map(|at| probe.implementation_of(at)) else {
        return false;
    };
    let generic = |node: NodeId| {
        probe
            .children(node)
            .iter()
            .any(|child| probe.kind_of(*child) == Some(syntax::TYPE_PARAMETER))
    };
    let Some(class) = probe
        .syntactic_parent(at)
        .filter(|parent| probe.kind_of(*parent).is_some_and(declares_a_class))
    else {
        return false;
    };
    if probe.kind_of(at) != Some(syntax::METHOD_DECLARATION)
        || !probe.has_a_body(at)
        || generic(at)
        || generic(class)
    {
        return false;
    }
    parameters_of(probe, at)
        .into_iter()
        .any(|parameter| no_representation(probe, parameter))
        || probe.unrepresentable_result(at).is_some()
}

fn no_representation(probe: &FuncBuilder<'_>, parameter: NodeId) -> bool {
    let children = probe.children(parameter);
    if children
        .iter()
        .any(|child| probe.kind_of(*child) == Some(syntax::DOT_DOT_DOT_TOKEN))
    {
        return false;
    }
    children
        .into_iter()
        .find(|child| {
            matches!(
                probe.kind_of(*child),
                Some(
                    syntax::IDENTIFIER
                        | syntax::OBJECT_BINDING_PATTERN
                        | syntax::ARRAY_BINDING_PATTERN
                )
            )
        })
        .is_some_and(|name| {
            !probe.annotates_this(name)
                && probe.type_of(name).is_none()
                && !probe
                    .node(name)
                    .symbol
                    .is_some_and(|symbol| probe.holds_a_kept_tag(symbol.0))
                && !elision_patterns::takes_any_iterable(probe, parameter)
        })
}

impl FuncBuilder<'_> {
    /// What a function returns where that has no representation and is not
    /// nothing: the type [`Self::return_type_of`] refuses it for.
    pub(super) fn unrepresentable_result(&self, id: NodeId) -> Option<TypeId> {
        if self.declared_return(id).is_some() {
            return None;
        }
        let returned = self.declared_result_type(id)?;
        let is_nothing = matches!(
            self.snapshot
                .types
                .get(returned.0 as usize)
                .map(|record| &record.kind),
            Some(TypeKind::Void | TypeKind::Undefined)
        );
        // A generator returns a `Generator<...>`, which has no representation
        // -- but refusing it here names the *consequence* and buries the cause.
        // The body's `yield` is the cause, it is refused by name, and its
        // message is the one a work-list can group by. So this defers, and the
        // `void` its caller answers never survives: the `yield` refuses the
        // function before anything reads it.
        (!is_nothing && !self.mentions(id, syntax::YIELD_EXPRESSION)).then_some(returned)
    }
}
