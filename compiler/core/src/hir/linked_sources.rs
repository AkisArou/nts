//! What a program reaches of a library's source provider.
//!
//! A source module that supplies a library namespace (`lower::library_classes`)
//! brings every class of the namespace, and a program uses a few. [`settle`]
//! runs first in preparation, on the program lowering made, and keeps what the
//! program's roots reach, by the walk that prunes (`reachable`):
//!
//! - a provider body nothing reaches goes before any pass pays for it;
//! - a provider constant nothing reaches a read of is not evaluated;
//! - a provider body that lowering refused is reported when something reaches
//!   it: a call, a dispatch row, a printer or a conversion the runtime calls.
//!   A refusal nothing reaches is about code this program does not contain.
//!
//! The application's own functions and refusals are untouched, whether or not
//! anything reaches them.

use std::ops::Range;

use nts_diagnostics::{Location, SourceId};
use rustc_hash::{FxHashMap, FxHashSet};

use super::lower::{CONVERSION_HOOK, Lowered, MODULE_INIT};
use super::{
    BlockId, Callee, Func, HirType, ManagedType, OpKind, Printed, Program, Terminator, TypeId,
    has_a_closure_body, reachable,
};

/// The provider modules a program links, and their skippable constants.
#[derive(Debug, Clone, Default)]
pub(super) struct LinkedSources {
    pub(super) files: FxHashSet<SourceId>,
    /// By the function that evaluates them.
    pub(super) constants: FxHashMap<String, Vec<Constant>>,
}

/// A module constant whose evaluation only its readers can observe, as a
/// region of the evaluation: entered at `entry`, left to `continuation`.
#[derive(Debug, Clone)]
pub(super) struct Constant {
    pub(super) entry: BlockId,
    pub(super) continuation: BlockId,
    pub(super) values: Range<usize>,
}

pub(super) fn settle(lowered: &mut Lowered, roots: reachable::Roots<'_>) {
    let linked = std::mem::take(&mut lowered.linked);
    if linked.files.is_empty() {
        return;
    }
    let provided = |location: Location| linked.files.contains(&location.file);
    // Module evaluation is one function, the application's, whose first
    // statement may be a provider's.
    let bundled = |func: &Func| func.name != MODULE_INIT && provided(func.origin.location);
    // Nothing outside the program calls a provider: its `export` is for the
    // module that links it.
    for func in &mut lowered.program.funcs {
        func.exported &= !bundled(func);
    }
    // The runtime enters a conversion hook through its class's descriptor,
    // which the walk follows from the class's instances; every other function
    // of the application is compiled, reached or not, with what it calls.
    let application = |func: &Func| !bundled(func) && !func.name.ends_with(CONVERSION_HOOK);
    let kept = lowered
        .program
        .funcs
        .iter()
        .filter(|func| application(func))
        .map(|func| func.name.as_str())
        .collect();
    let names = reached(&lowered.program, roots, kept);
    let misfits = misfits(&lowered.program, &names.held);
    lowered
        .program
        .funcs
        .retain(|func| names.held.contains(&func.name) || application(func));
    skip_unread(lowered, &linked.constants);

    let refused: FxHashMap<Location, bool> =
        lowered
            .program
            .uncompiled
            .iter()
            .fold(FxHashMap::default(), |mut refused, body| {
                if let Some(at) = body.refused_at {
                    *refused.entry(at).or_default() |=
                        names.missing.contains(&body.name) || misfits.contains(&body.name);
                }
                refused
            });
    lowered.diagnostics.retain(|diagnostic| {
        !provided(diagnostic.primary) || refused.get(&diagnostic.primary).is_none_or(|used| *used)
    });
}

/// What `kept` reaches, with the body of each function value it makes and each
/// refused conversion it asks for: a value carries the body whether or not a
/// call of it is in sight.
fn reached(program: &Program, roots: reachable::Roots<'_>, kept: Vec<&str>) -> reachable::Names {
    let present: FxHashSet<&str> = program
        .funcs
        .iter()
        .map(|func| func.name.as_str())
        .collect();
    let mut bodies: FxHashMap<TypeId, Vec<String>> = FxHashMap::default();
    for layout in &program.layouts {
        for ty in layout.types.iter().filter(|ty| has_a_closure_body(**ty)) {
            let mut named: Vec<String> = layout.methods.values().cloned().collect();
            // A refused body leaves its closure a table with no row.
            if named.is_empty() {
                named.push(format!("{}#call", layout.name));
            }
            bodies.insert(*ty, named);
        }
    }
    let mut entries: FxHashSet<&str> = kept.into_iter().collect();
    loop {
        let mut names = reachable::names(program, roots, entries.iter().copied().collect());
        let made: Vec<&str> = program
            .funcs
            .iter()
            .filter(|func| names.held.contains(&func.name))
            .flat_map(|func| {
                let ops = func.blocks.iter().flat_map(|block| &block.ops);
                ops.filter_map(|value| super::made_class(func.value(*value)))
            })
            .filter_map(|ty| bodies.get(&ty))
            .flatten()
            .map(String::as_str)
            .filter(|body| !names.held.contains(*body))
            .collect();
        let conversions = refused_conversions(program, &names);
        let (found, lost): (Vec<&str>, Vec<&str>) = made
            .into_iter()
            .chain(conversions.iter().map(String::as_str))
            .partition(|body| present.contains(body));
        let before = entries.len();
        entries.extend(
            found
                .into_iter()
                .filter_map(|body| present.get(body).copied()),
        );
        if entries.len() == before {
            names.missing.extend(lost.into_iter().map(str::to_owned));
            return names;
        }
    }
}

/// The refused methods an interface call can mean and its table leaves out.
///
/// A method refused for its signature fills no row, so a call of its name
/// through an interface reaches the other implementations alone. It counts as
/// reached where the program makes its class and calls that name on a
/// receiver no class declares.
fn misfits(program: &Program, held: &FxHashSet<String>) -> FxHashSet<String> {
    let classes: FxHashSet<TypeId> = program
        .classes
        .iter()
        .flat_map(|class| class.types.iter().copied())
        .collect();
    let receivers: FxHashMap<&str, TypeId> = program
        .funcs
        .iter()
        .filter_map(|func| match func.params.first()?.ty {
            HirType::Managed(ManagedType::Object(ty)) => Some((func.name.as_str(), ty)),
            _ => None,
        })
        .collect();
    let mut made: FxHashSet<TypeId> = FxHashSet::default();
    let mut called: FxHashSet<&str> = FxHashSet::default();
    for func in program
        .funcs
        .iter()
        .filter(|func| held.contains(&func.name))
    {
        for value in func.blocks.iter().flat_map(|block| &block.ops) {
            let op = func.value(*value);
            made.extend(super::made_class(op));
            if let OpKind::Call {
                callee: Callee::Direct(name) | Callee::Virtual { declared: name, .. },
                ..
            } = &op.kind
                && receivers
                    .get(name.as_str())
                    .is_some_and(|receiver| !classes.contains(receiver))
                && let Some((_, member)) = name.split_once('#')
            {
                called.insert(member);
            }
        }
    }
    let made: FxHashSet<&str> = program
        .layouts
        .iter()
        .filter(|layout| layout.types.iter().any(|ty| made.contains(ty)))
        .map(|layout| layout.name.as_str())
        .collect();
    program
        .uncompiled
        .iter()
        .filter(|body| {
            body.name
                .split_once('#')
                .is_some_and(|(class, member)| made.contains(class) && called.contains(member))
        })
        .map(|body| body.name.clone())
        .collect()
}

/// The methods a conversion the program makes would call and cannot. The table
/// of conversions holds no row for one, so no edge of the walk names it: a
/// value of its class stops the program instead of printing.
fn refused_conversions(program: &Program, names: &reachable::Names) -> Vec<String> {
    let mut methods: Vec<String> = names
        .held
        .iter()
        .filter_map(|name| name.strip_suffix(CONVERSION_HOOK))
        .map(str::to_owned)
        .collect();
    for &at in &names.printed {
        let mut layout = &program.layouts[at];
        let by_class = program.printed_classes.get(&layout.name);
        let refused = program
            .printed
            .get(&layout.name)
            .into_iter()
            .chain(by_class.into_iter().flat_map(|classes| classes.values()))
            .any(|printed| *printed == Printed::Refused);
        if !refused {
            continue;
        }
        methods.push(format!("{}#toString", layout.name));
        while let Some(base) = program.base_layout(layout) {
            layout = &program.layouts[base];
            methods.push(format!("{}#toString", layout.name));
        }
    }
    methods
}

/// Jump over each constant no placed read outside skipped constants reads.
fn skip_unread(lowered: &mut Lowered, constants: &FxHashMap<String, Vec<Constant>>) {
    for (name, constants) in constants {
        let Some(at) = lowered
            .program
            .funcs
            .iter()
            .position(|func| func.name == *name)
        else {
            continue;
        };
        let elsewhere: FxHashSet<u32> = lowered
            .program
            .funcs
            .iter()
            .enumerate()
            .filter(|(other, _)| *other != at)
            .flat_map(|(_, func)| globals(func, |_| true))
            .filter_map(|(global, read)| read.then_some(global))
            .collect();
        let func = &mut lowered.program.funcs[at];
        let region_of = |value: usize| {
            constants
                .iter()
                .position(|constant| constant.values.contains(&value))
        };
        let mut read = elsewhere;
        read.extend(
            globals(func, |value| region_of(value).is_none())
                .into_iter()
                .filter_map(|(global, read)| read.then_some(global)),
        );
        // A constant kept reads others, so to a fixpoint.
        let mut kept = vec![false; constants.len()];
        loop {
            let mut grown = false;
            for (region, constant) in constants.iter().enumerate() {
                if kept[region] {
                    continue;
                }
                let touched = globals(func, |value| constant.values.contains(&value));
                if touched
                    .iter()
                    .any(|(global, reads)| !reads && read.contains(global))
                {
                    kept[region] = true;
                    grown = true;
                    read.extend(
                        touched
                            .into_iter()
                            .filter_map(|(global, reads)| reads.then_some(global)),
                    );
                }
            }
            if !grown {
                break;
            }
        }
        for (constant, _) in constants.iter().zip(kept).filter(|(_, kept)| !kept) {
            let entry = &mut func.blocks[constant.entry.0 as usize];
            entry.ops.clear();
            entry.terminator = Terminator::Jump {
                target: constant.continuation,
                args: Vec::new(),
            };
        }
    }
}

/// Each global a placed operation of `func` reads (`true`) or writes, of the
/// values `within` picks.
fn globals(func: &Func, within: impl Fn(usize) -> bool) -> Vec<(u32, bool)> {
    func.blocks
        .iter()
        .flat_map(|block| &block.ops)
        .filter(|value| within(value.0 as usize))
        .filter_map(|value| match func.value(*value).kind {
            OpKind::GlobalGet(global) => Some((global, true)),
            OpKind::GlobalSet { global, .. } => Some((global, false)),
            _ => None,
        })
        .collect()
}
