//! How an object prints: JavaScript's `ToString` of an object, decided once per
//! layout ([`Program::printed`]) and read by the runtime off the descriptor
//! (`NtsDescriptor.to_string`) for `String(o)`, `${o}` and an array's text.
//!
//! JavaScript asks the prototype chain for `toString`, so the answer is a fact
//! about the type:
//! - a class's own `toString(): string`, the implementation its chain resolves
//!   to;
//! - the `Error` family's `Error.prototype.toString`, which this compiler writes
//!   per layout ([`error_rule_name`]) over that layout's own `name` and
//!   `message` -- per layout and not once, because `Error`, `TypeError` and
//!   `RangeError` can be three layouts with no base relation, and one function
//!   typed to take an `Error` would be a type confusion every backend but the
//!   JVM's verifier lets pass;
//! - `"[object Object]"` for an object whose chain adds nothing, which is not a
//!   fallback but that object's text;
//! - a function's text for a closure or a class token, with the name
//!   [`Program::function_names`] gives it, and none for a bound function;
//! - and a refusal, by name at run time, where nothing here says how: a tuple,
//!   a frame, an object literal whose own `toString` is a member this compiler
//!   cannot call through the descriptor, and a layout whose types would print
//!   differently from one another.
//!
//! **Per layout, because a descriptor is.** Structurally identical types share
//! a layout, and a value of any of them carries its descriptor; where they
//! would not print alike, which is printed cannot be told from the descriptor,
//! so the layout refuses rather than print one type's text for another's value.

use super::{Lowered, printed};
use std::collections::BTreeMap;

use nts_diagnostics::Location;
use nts_semantic_schema::{GeneratedReason, Origin, SemanticSnapshot, TypeId, TypeKind};

use super::{
    BinOp, Block, BlockId, ClosureInfo, ClosureSource, Facts, Func, Hierarchy, HirType, Layout,
    ManagedType, Naming, Op, OpKind, Param, ParamShape, Program, Terminator, ValueId,
    closure_index,
};
use crate::hir::{Printed, reference_presence::Guards};

mod edges;
#[cfg(test)]
mod erased_arrays_tests;
mod error_members;
pub(super) mod primitive;
mod uncaught;
pub(super) use edges::{ClassTarget, Plan, conversion_inputs};

/// A potential poll, kept only while its descriptor can call one of these
/// raising entries. Names and `ValueIds` follow the same entry/body split as
/// lowering's other recorded sites, before any optimization renumbers values.
#[derive(Debug, Clone)]
pub(super) struct Check {
    pub function: String,
    pub flag: ValueId,
    pub taken: ValueId,
    pub entries: std::sync::Arc<[String]>,
    pub formatter: Option<ValueId>,
    pub conversion_errors: Vec<ValueId>,
    pub array_elements_may_throw: bool,
}

fn retain_printers(program: &mut Program) {
    let present = program.funcs.iter().map(|func| func.name.clone()).collect();
    crate::hir::reachable::retain_printed(program, &present);
}

fn settle_checks(
    program: &mut Program,
    checks: &mut Vec<Check>,
    joins_symbols: impl Fn(&Func, ValueId) -> bool,
) {
    if checks.is_empty() {
        return;
    }
    retain_printers(program);
    let mut selected: rustc_hash::FxHashSet<&str> = program
        .printing_functions()
        .chain(
            program
                .primitive_descriptors
                .values()
                .flat_map(crate::hir::PrimitiveMethods::entries)
                .filter_map(|name| name.strip_suffix(crate::hir::lower::CONVERSION_HOOK)),
        )
        .collect();
    let has_complex_string_hook = program
        .primitive_descriptors
        .values()
        .any(|methods| methods.to_string.is_some());
    let getters: Vec<_> = program
        .funcs
        .iter()
        .filter(|func| {
            error_members::is_accessor_rule(&func.name) && selected.contains(func.name.as_str())
        })
        .flat_map(error_members::getter_calls)
        .collect();
    selected.extend(getters);
    let functions: rustc_hash::FxHashMap<&str, usize> = program
        .funcs
        .iter()
        .enumerate()
        .map(|(at, func)| (func.name.as_str(), at))
        .collect();
    // Resolve names before mutating bodies; no signature/presence criterion is
    // re-derived here. Program::printed is the callback selection authority.
    let mut clear = Vec::new();
    checks.retain_mut(|check| {
        let Some(&at) = functions.get(check.function.as_str()) else {
            return false;
        };
        let func = &program.funcs[at];
        let formatter = check
            .formatter
            .and_then(|value| func.values.get(value.0 as usize));
        let descriptor_formatter = formatter
            .is_some_and(|op| crate::hir::reachable::converts_through_a_descriptor(&op.kind));
        let known_raising = formatter.and_then(|op| match &op.kind {
            OpKind::Call {
                callee: super::Callee::Direct(name),
                ..
            } => functions.get(name.as_str()).map(|&at| {
                let printer = &program.funcs[at];
                printer.raises || error_members::accessor_can_raise(printer)
            }),
            OpKind::ConstString(_) => Some(false),
            _ => None,
        });
        if descriptor_formatter
            && let Some(Op {
                kind: OpKind::Call { args, .. },
                ..
            }) = formatter
            && let Some(&value) = args.first()
        {
            // The refusal cascade can drop callbacks but cannot add array
            // operands. Keep this operand fact when it settles checks again.
            check.array_elements_may_throw |= joins_symbols(func, value);
        }
        let can_make_markers =
            descriptor_formatter && (has_complex_string_hook || check.array_elements_may_throw);
        if !can_make_markers {
            clear.extend(check.conversion_errors.iter().map(|&test| (at, test)));
        }
        if known_raising.unwrap_or_else(|| {
            can_make_markers
                || check
                    .entries
                    .iter()
                    .any(|entry| selected.contains(entry.as_str()))
        }) {
            true
        } else {
            clear.extend([(at, check.flag), (at, check.taken)]);
            false
        }
    });
    for (at, test) in clear {
        if let Some(op) = program.funcs[at].values.get_mut(test.0 as usize) {
            op.kind = match &op.kind {
                OpKind::Call {
                    callee: super::Callee::External(name),
                    ..
                } if name == "nts_raising" => OpKind::ConstInt(0),
                OpKind::Call {
                    callee: super::Callee::External(name),
                    ..
                } if name == "nts_raise_take" => OpKind::ConstUndefined,
                OpKind::Binary { op: BinOp::Eq, .. } => OpKind::ConstBool(false),
                _ => continue,
            };
        }
    }
}

/// Decide [`Program::printed`] for every layout, and write the error rule for
/// each error layout that prints by it.
pub(super) fn decide(
    snapshot: &SemanticSnapshot,
    hierarchy: &Hierarchy,
    closures: &[ClosureInfo],
    naming: &Naming,
    program: &mut Program,
) {
    let mut printed = BTreeMap::new();
    let mut classes: BTreeMap<String, BTreeMap<u32, Printed>> = BTreeMap::new();
    let mut written = Vec::new();
    let identities = crate::hir::ClassLayouts::new(program);
    for layout in &program.layouts {
        // The error rule is one function per layout, written the first time an
        // answer names it; a layout whose fields do not carry it refuses.
        let mut rules = BTreeMap::new();
        let mut settle = |answer: Printed, types: &[TypeId]| {
            let Printed::By(name) = &answer else {
                return answer;
            };
            let accessor = error_members::is_accessor_rule(name);
            if !accessor && *name != error_rule_name(layout) {
                return answer;
            }
            if *rules.entry(name.clone()).or_insert_with(|| {
                let func = if accessor {
                    error_members::printer(layout, types, naming, program, name)
                } else {
                    error_to_string(layout)
                };
                if let Some(func) = func {
                    written.push(func);
                    true
                } else {
                    false
                }
            }) {
                answer
            } else {
                Printed::Refused
            }
        };
        let answer = printing(
            snapshot,
            hierarchy,
            closures,
            naming,
            program,
            layout,
            &program.base_descriptor_types(layout),
        );
        printed.insert(layout.name.clone(), settle(answer, &layout.types));
        // Each class sharing the layout prints as its own types agree, which
        // the layout's entry -- the agreement of every type -- cannot say
        // when two classes of one shape print differently.
        for class in identities.at(layout).distinct() {
            let own: Vec<TypeId> = layout
                .types
                .iter()
                .copied()
                .filter(|ty| class.types.contains(ty))
                .collect();
            let answer = printing(snapshot, hierarchy, closures, naming, program, layout, &own);
            classes
                .entry(layout.name.clone())
                .or_default()
                .insert(class.symbol, settle(answer, &own));
        }
    }
    program.funcs.extend(written);
    program.printed = printed;
    program.printed_classes = classes;
    program.error_message_owners = naming.printers.error_message_owners();
    uncaught::install(program, hierarchy, naming);
}

/// The compiler's `Error.prototype.toString` for one error layout.
fn error_rule_name(layout: &Layout) -> String {
    format!("{}@toString", layout.name)
}

/// A descriptor's accessor-based printer supplies values through call
/// results. The fixed-field write bound cannot establish their lengths.
pub(in crate::hir) fn is_accessor_error_printer(name: &str) -> bool {
    error_members::is_accessor_rule(name)
}

/// Whether a fixed-field error printer can build `name: message` past the string
/// limit, and so answer the refused string ([`error_to_string`]): whether the
/// longest `name` and `message` the program can write into an error that
/// prints by its rule, with the `": "` between them, can pass it.
///
/// Every write of an error's field is a [`OpKind::FieldSet`] or an
/// [`OpKind::OpenFieldSet`] arm: the constructor's, a subclass's `super`
/// call's and the program's own. A write through an erased object is
/// refused. A length nothing bounds is the limit itself.
pub(in crate::hir) fn errors_can_refuse(program: &Program) -> bool {
    let units = f64::from(program.string_limit.units());
    let string = HirType::Managed(ManagedType::String);
    // Each type of a layout that prints by its error rule, with the indices
    // of its `name` and `message`.
    let mut printed: rustc_hash::FxHashMap<TypeId, [Option<u32>; 2]> =
        rustc_hash::FxHashMap::default();
    for layout in &program.layouts {
        let rule = error_rule_name(layout);
        if !program
            .printing_functions_of(layout)
            .any(|name| name == rule)
        {
            continue;
        }
        let field = |named: &str| {
            layout
                .fields
                .iter()
                .position(|field| field.name.is_name(named) && field.ty == string)
                .and_then(|at| u32::try_from(at).ok())
        };
        let fields = [field("name"), field("message")];
        for ty in &layout.types {
            printed.insert(*ty, fields);
        }
    }
    if printed.is_empty() {
        return false;
    }
    let mut longest = [0.0_f64; 2];
    for func in &program.funcs {
        let mut write = |ty: TypeId, field: u32, value: ValueId| {
            let Some(fields) = printed.get(&ty) else {
                return;
            };
            for (at, named) in fields.iter().enumerate() {
                if *named == Some(field) {
                    let hi = crate::hir::memory::storage::string_span(func, value).map_or(
                        units,
                        |span| {
                            if span.hi.is_nan() {
                                units
                            } else {
                                span.hi.min(units)
                            }
                        },
                    );
                    longest[at] = longest[at].max(hi);
                }
            }
        };
        for &id in func.blocks.iter().flat_map(|block| &block.ops) {
            match &func.value(id).kind {
                OpKind::FieldSet {
                    object,
                    field,
                    value,
                } => {
                    if let HirType::Managed(ManagedType::Object(ty)) = func.value(*object).ty {
                        write(ty, *field, *value);
                    }
                }
                OpKind::OpenFieldSet { arms, value, .. } => {
                    for arm in arms {
                        write(arm.ty, arm.field, *value);
                    }
                }
                _ => {}
            }
        }
    }
    longest[0] + 2.0 + longest[1] > units
}

/// How the objects of `types`, some of `layout`'s, print: the answer every
/// one of them agrees on. See the module documentation.
fn printing(
    snapshot: &SemanticSnapshot,
    hierarchy: &Hierarchy,
    closures: &[ClosureInfo],
    naming: &Naming,
    program: &Program,
    layout: &Layout,
    types: &[TypeId],
) -> Printed {
    if let Some(closure) = layout
        .types
        .iter()
        .find(|ty| super::super::is_closure_type(**ty))
    {
        let bound = closures
            .get(closure_index(*closure))
            .is_some_and(|closure| closure.source == ClosureSource::Bound);
        return if bound {
            Printed::BoundFunction
        } else {
            Printed::Function
        };
    }
    if layout.types.iter().any(|ty| is_a_class_token(*ty)) {
        return Printed::Function;
    }
    if super::super::is_tuple_layout_name(&layout.name) {
        return Printed::Refused;
    }
    let answers: Vec<Printed> = types
        .iter()
        .map(|ty| {
            if hierarchy.is_an_error(*ty) {
                return own_to_string(naming, program, *ty).unwrap_or_else(|| {
                    Printed::By(error_members::rule_name(
                        layout,
                        naming.printers.error_getters(*ty),
                    ))
                });
            }
            if ty.0 >= super::super::SYNTHETIC_TYPE_FLOOR {
                // A frame, a boxed record, a foreign class: nothing a program
                // prints, and nothing here says how.
                return Printed::Refused;
            }
            if hierarchy.name.contains_key(ty) {
                return own_to_string(naming, program, *ty).unwrap_or({
                    if holds_its_to_string(layout) {
                        Printed::Refused
                    } else {
                        Printed::Object
                    }
                });
            }
            if declares_how_it_prints(snapshot, *ty) {
                return Printed::Refused;
            }
            Printed::Object
        })
        .collect();
    match answers.split_first() {
        Some((first, rest)) if rest.iter().all(|answer| answer == first) => first.clone(),
        _ => Printed::Refused,
    }
}

/// A class's own `toString`, the implementation its chain resolves to, where it
/// declares one: `Printed::By` it if it is compiled and takes the object and
/// answers a string, and refused otherwise. `None` where the chain declares
/// none.
fn own_to_string(naming: &Naming, program: &Program, ty: TypeId) -> Option<Printed> {
    let target = match naming.printers.class_target(ty) {
        edges::ClassTarget::Default => return None,
        edges::ClassTarget::Unavailable | edges::ClassTarget::SetterOnly => {
            return Some(Printed::Refused);
        }
        edges::ClassTarget::Method(target) => target,
    };
    let name = target.entry_name(naming.throwing.contains(&target.symbol));
    let callable = program.funcs.iter().any(|func| {
        func.name == name
            && func.params.len() == 1
            && func.return_type == HirType::Managed(ManagedType::String)
    });
    Some(if callable {
        Printed::By(name)
    } else {
        Printed::Refused
    })
}

/// Whether an object type says something about how it prints that a
/// descriptor cannot carry: its own `toString` member (an object literal's,
/// which is a field or a table method of that literal and not a function the
/// runtime can name), or a `Symbol.toStringTag`, which changes
/// `"[object Object]"` itself.
fn declares_how_it_prints(snapshot: &SemanticSnapshot, ty: TypeId) -> bool {
    let Some(TypeKind::Object { properties }) =
        snapshot.types.get(ty.0 as usize).map(|record| &record.kind)
    else {
        return false;
    };
    properties.iter().any(|property| {
        property.name.is_name("toString")
            || snapshot.key_is_well_known(
                &property.name,
                nts_semantic_schema::WellKnownSymbol::ToStringTag,
            )
    })
}

/// Whether an object's `toString` is a function value in one of its fields, as
/// an object literal's is where it captures a variable: a member the prototype
/// chain does not have and the descriptor cannot name.
pub(super) fn holds_its_to_string(layout: &Layout) -> bool {
    layout
        .fields
        .iter()
        .any(|field| field.name.is_name("toString"))
}

/// A class used as a value: a program class's token or a provided one's.
const fn is_a_class_token(ty: TypeId) -> bool {
    (ty.0 >= super::super::SYNTHETIC_CLASS_TOKENS && ty.0 < super::super::PROVIDED_ERRORS)
        || ty.0 >= super::super::CONSTRUCTOR_TOKENS
}

/// `Error.prototype.toString`, over one error layout's own fields:
///
/// ```text
/// name === "" ? message : message === "" ? name : name + ": " + message
/// ```
///
/// `name` and `message` are always strings here -- the constructor writes
/// both -- so the specification's `undefined` cases do not arise. `None` where
/// the layout does not lay them out as strings, and those errors refuse.
fn error_to_string(layout: &Layout) -> Option<Func> {
    let (name_at, message_at) = (
        error_field(layout, "name")?,
        error_field(layout, "message")?,
    );
    let this_ty = HirType::Managed(ManagedType::Object(*layout.types.first()?));
    let mut body = Body::new();
    let this = body.push(OpKind::Param(0), this_ty.clone());
    let string = HirType::Managed(ManagedType::String);
    let read = |body: &mut Body, field| {
        body.push(
            OpKind::FieldGet {
                object: this,
                field,
            },
            string.clone(),
        )
    };
    let name = read(&mut body, name_at);
    let message = read(&mut body, message_at);
    Some(finish_error_rule(
        body,
        Vec::new(),
        this,
        this_ty,
        name,
        message,
        error_rule_name(layout),
    ))
}

fn error_field(layout: &Layout, named: &str) -> Option<u32> {
    layout
        .fields
        .iter()
        .position(|field| {
            field.name.is_name(named) && field.ty == HirType::Managed(ManagedType::String)
        })
        .and_then(|at| u32::try_from(at).ok())
}

fn finish_error_rule(
    mut body: Body,
    mut blocks: Vec<Block>,
    first: ValueId,
    this_ty: HirType,
    name: ValueId,
    message: ValueId,
    rule: String,
) -> Func {
    let string = HirType::Managed(ManagedType::String);
    let entry = u32::try_from(blocks.len()).expect("an error printer has at most a few blocks");
    let zero = body.push(OpKind::ConstFloat(0.0), HirType::NUMBER);
    let unnamed = body.is_empty(name, zero);
    let b0 = span(first, unnamed);
    // b2: test the message.
    let no_message = body.is_empty(message, zero);
    let b2 = span(ValueId(unnamed.0 + 1), no_message);
    // b4: both.
    let colon = body.push(OpKind::ConstString(": ".into()), string.clone());
    let named = body.concat(name, colon);
    let text = body.concat(named, message);
    let b4 = span(colon, text);
    let block = |ops: Vec<ValueId>, terminator: Terminator| Block {
        params: Vec::new(),
        ops,
        terminator,
    };
    blocks.extend([
        block(b0, branch(unnamed, entry + 1, entry + 2)),
        block(Vec::new(), Terminator::Return(Some(message))),
        block(b2, branch(no_message, entry + 3, entry + 4)),
        block(Vec::new(), Terminator::Return(Some(name))),
        block(b4, Terminator::Return(Some(text))),
    ]);
    body.finish(rule, vec![("this", this_ty)], string, blocks)
}

/// A two-way branch between blocks by index, with no arguments.
const fn branch(cond: ValueId, then: u32, otherwise: u32) -> Terminator {
    Terminator::Branch {
        cond,
        then_target: BlockId(then),
        then_args: Vec::new(),
        else_target: BlockId(otherwise),
        else_args: Vec::new(),
    }
}

/// The values of a function written here rather than lowered from source, in
/// the order they are pushed, all at one generated origin.
struct Body {
    values: Vec<Op>,
    origin: Origin,
}

impl Body {
    fn new() -> Self {
        Self {
            values: Vec::new(),
            origin: Origin::generated(
                Location {
                    file: nts_diagnostics::SourceId(0),
                    span: nts_diagnostics::Span::new(0, 0),
                },
                GeneratedReason::AbiProjection,
            ),
        }
    }

    fn finish(
        self,
        name: String,
        params: Vec<(&str, HirType)>,
        return_type: HirType,
        blocks: Vec<Block>,
    ) -> Func {
        let params = params
            .into_iter()
            .map(|(name, ty)| Param {
                name: name.to_owned(),
                shape: ParamShape::Ordinary,
                ty,
                origin: self.origin.clone(),
                known: Facts::TOP,
                written: None,
            })
            .collect();
        Func {
            name,
            params,
            return_type,
            values: self.values,
            blocks,
            origin: self.origin,
            exported: false,
            raises: false,
            initializes_receiver: false,
            abstract_declaration: false,
            async_result: None,
            frame: None,
            obligations: Vec::new(),
            exact: rustc_hash::FxHashMap::default(),
            written_return: None,
            result_absent: crate::hir::Absent::Impossible,
            validation: None,
            written_return_elements: Vec::new(),
        }
    }

    fn call(&mut self, callee: super::Callee, args: Vec<ValueId>, ty: HirType) -> ValueId {
        self.push(
            OpKind::Call {
                callee,
                args,
                frame: None,
            },
            ty,
        )
    }

    fn push(&mut self, kind: OpKind, ty: HirType) -> ValueId {
        let id = ValueId(u32::try_from(self.values.len()).unwrap_or(u32::MAX));
        self.values.push(Op {
            kind,
            ty,
            origin: self.origin.clone(),
        });
        id
    }

    /// Whether a string is `""`: its length against a zero already pushed.
    fn is_empty(&mut self, text: ValueId, zero: ValueId) -> ValueId {
        let length = self.push(OpKind::Length(text), HirType::NUMBER);
        self.push(
            OpKind::Binary {
                op: BinOp::Eq,
                lhs: length,
                rhs: zero,
            },
            HirType::Bool,
        )
    }

    fn concat(&mut self, lhs: ValueId, rhs: ValueId) -> ValueId {
        self.push(
            OpKind::Binary {
                op: BinOp::Concat,
                lhs,
                rhs,
            },
            HirType::Managed(ManagedType::String),
        )
    }
}

/// The ids from `from` to `to`: a block's ops, when they were pushed in order.
fn span(from: ValueId, to: ValueId) -> Vec<ValueId> {
    (from.0..=to.0).map(ValueId).collect()
}

/// `String(o)` where the type settles how `o` prints: the conversion the
/// lowering routed through the runtime -- `nts_value_to_string` of an `Erase`
/// -- made its direct form.
///
/// - a call of the one function every layout the type can be prints by: a
///   class's `toString`, or an error layout's rule;
/// - the constant text, where that is `"[object Object]"`;
/// - the typed join, for an array of numbers or of strings.
///
/// Only where every layout a value of the static type can be prints alike: a
/// class and everything that extends it. An interface or a literal's type can
/// be any object of its shape, so its conversion stays the runtime's, which
/// asks the object. The table ([`Program::printed`]) is the one authority for
/// both, so the direct form and the runtime's cannot print differently -- and
/// the runtime one is a load, an indirect call and the erasing, where this is
/// a call or nothing.
pub(super) fn finalize(
    snapshot: &SemanticSnapshot,
    hierarchy: &Hierarchy,
    lowered: &mut Lowered,
) -> bool {
    let program = &mut lowered.program;
    if !lowered.arrivals.printer_checks.is_empty() {
        retain_printers(program);
    }
    // Each laid-out type's answer, through its class where it shares its
    // layout with others (`Program::printing`), found once: `direct_form`
    // asks it for every conversion while the bodies are being rewritten.
    let mut by_type: BTreeMap<TypeId, (usize, Printed)> = BTreeMap::new();
    let identities = crate::hir::ClassLayouts::new(program);
    for (at, layout) in program.layouts.iter().enumerate() {
        let classes = identities.at(layout);
        for ty in &layout.types {
            let class = classes.distinct_for(*ty);
            if let Some(answer) = program.printing(layout, class)
                && program
                    .primitive_methods(layout, class)
                    .is_none_or(|methods| methods.to_string.is_none())
            {
                by_type.insert(*ty, (at, answer.clone()));
            }
        }
    }
    let functions: rustc_hash::FxHashSet<String> =
        program.printing_functions().map(str::to_owned).collect();
    let layouts = program.layouts.clone();
    let string_limit = program.string_limit;
    let printing = Printing {
        layouts: &layouts,
        by_type: &by_type,
        functions: &functions,
    };
    for func in &mut program.funcs {
        let guards = std::cell::OnceCell::new();
        let rewrites: Vec<(usize, Direct)> = func
            .values
            .iter()
            .enumerate()
            .filter_map(|(at, op)| {
                let present = |value| tested_present(func, &guards, at, value);
                direct_form(snapshot, hierarchy, &printing, func, op, present)
                    .map(|form| (at, form))
            })
            .collect();
        for (at, form) in rewrites {
            match form {
                Direct::Call(function, object) => {
                    func.values[at].kind = OpKind::Call {
                        callee: super::Callee::Direct(function),
                        args: vec![object],
                        frame: None,
                    };
                }
                Direct::Text(text) => {
                    func.values[at].kind = OpKind::ConstString(text.to_owned().into());
                }
                // The bounded join, as `join` is: the conversion tests its
                // answer for the refusal past the limit (`printer_text`).
                Direct::Join(helper, array) => {
                    let comma = ValueId(u32::try_from(func.values.len()).unwrap_or(u32::MAX));
                    let limit = ValueId(comma.0 + 1);
                    let origin = func.values[at].origin.clone();
                    func.values.push(Op {
                        kind: OpKind::ConstString(",".into()),
                        ty: HirType::Managed(ManagedType::String),
                        origin: origin.clone(),
                    });
                    func.values.push(Op {
                        kind: OpKind::ConstInt(i128::from(string_limit.units())),
                        ty: crate::hir::runtime::STRING_JOIN_LIMIT_TYPE,
                        origin,
                    });
                    let call = ValueId(u32::try_from(at).unwrap_or(u32::MAX));
                    if let Some(block) = func
                        .blocks
                        .iter_mut()
                        .find(|block| block.ops.contains(&call))
                    {
                        let position = block.ops.iter().position(|op| *op == call).unwrap_or(0);
                        block.ops.splice(position..position, [comma, limit]);
                    }
                    func.values[at].kind = OpKind::Call {
                        callee: super::Callee::External(helper.to_owned()),
                        args: vec![array, comma, limit],
                        frame: None,
                    };
                }
            }
        }
    }
    let erased = may_erase_a_joined_object(snapshot, hierarchy, program);
    let erased_arrays = erased == JoinedText::Array;
    settle_checks(
        program,
        &mut lowered.arrivals.printer_checks,
        |func, value| may_join_a_symbol(snapshot, hierarchy, erased_arrays, func, value),
    );
    erased != JoinedText::None
}

/// How every laid-out type prints, as `direct_form` asks it.
struct Printing<'a> {
    layouts: &'a [Layout],
    /// A type's layout, by index, and its answer.
    by_type: &'a BTreeMap<TypeId, (usize, Printed)>,
    /// Every function some descriptor prints by.
    functions: &'a rustc_hash::FxHashSet<String>,
}

/// What a conversion becomes where its type settles it.
enum Direct {
    Call(String, ValueId),
    Text(&'static str),
    Join(&'static str, ValueId),
}

/// Whether a test before the operation `at` settled that `value` is no null,
/// where its type does not say so.
fn tested_present(
    func: &Func,
    guards: &std::cell::OnceCell<Guards>,
    at: usize,
    value: ValueId,
) -> bool {
    let placed = func.blocks.iter().enumerate().find_map(|(index, block)| {
        let position = block.ops.iter().position(|op| op.0 as usize == at)?;
        Some((BlockId(u32::try_from(index).ok()?), position))
    });
    placed.is_some_and(|(block, position)| {
        guards
            .get_or_init(|| Guards::of(func))
            .at(func, value, block, position)
    })
}

/// The direct form of one operation, if it is a conversion the type settles.
/// `present` says that a value which may be a null by its type is none here.
fn direct_form(
    snapshot: &SemanticSnapshot,
    hierarchy: &Hierarchy,
    printing: &Printing<'_>,
    func: &Func,
    op: &Op,
    present: impl Fn(ValueId) -> bool,
) -> Option<Direct> {
    let OpKind::Call {
        callee: super::Callee::External(name),
        args,
        frame: None,
    } = &op.kind
    else {
        return None;
    };
    let [erased] = args.as_slice() else {
        return None;
    };
    if name != "nts_value_to_string" {
        return None;
    }
    // A null has none of what its type prints by: the runtime reads its tag.
    let OpKind::Erase { value, absent, .. } = func.values[erased.0 as usize].kind else {
        return None;
    };
    if absent != super::Absent::Impossible && !present(value) {
        return None;
    }
    if crate::hir::claims::is_claim(&func.values[value.0 as usize].kind) {
        return None;
    }
    match &func.values[value.0 as usize].ty {
        HirType::Managed(ManagedType::Object(ty)) if is_a_class(snapshot, hierarchy, *ty) => {
            // Every type a value of the class can be, each with its layout and
            // how it prints: per type, because two classes of one layout can
            // print differently.
            let (candidates, answers): (Vec<&Layout>, Vec<Option<&Printed>>) = printing
                .layouts
                .iter()
                .flat_map(|layout| {
                    layout
                        .types
                        .iter()
                        .filter(|candidate| hierarchy.descends(**candidate, *ty))
                        .map(move |candidate| (layout, candidate))
                })
                .map(|(layout, candidate)| {
                    (
                        layout,
                        printing.by_type.get(candidate).map(|(_, answer)| answer),
                    )
                })
                .unzip();
            let first = (*answers.first()?)?;
            if answers.iter().all(|answer| *answer == Some(first)) {
                return match first {
                    Printed::By(function) => Some(Direct::Call(function.clone(), value)),
                    Printed::Object => Some(Direct::Text("[object Object]")),
                    Printed::Function | Printed::BoundFunction | Printed::Refused => None,
                };
            }
            // **An error family, each layout with its own rule.** The rules are
            // one rule over the same two fields, and every candidate extends
            // the static type, so its fields sit where the static type's do:
            // the static type's own rule answers for all of them. Not where
            // any of them declares its own `toString`.
            let own = printing
                .by_type
                .get(ty)
                .map(|(at, _)| error_rule_name(&printing.layouts[*at]))?;
            // The allocation itself proves the class even when the static
            // type has an accessor-bearing descendant elsewhere.
            let exact = super::super::made_class(func.value(value)) == Some(*ty);
            if exact
                && answers.iter().any(|answer| matches!(answer, Some(Printed::By(name)) if error_members::is_accessor_rule(name)))
                && printing.by_type.get(ty).is_some_and(|(_, answer)| matches!(answer, Printed::By(name) if name == &own))
            {
                return Some(Direct::Call(own, value));
            }
            let every_one_a_rule = candidates
                .iter()
                .zip(&answers)
                .all(|(layout, answer)| *answer == Some(&Printed::By(error_rule_name(layout))));
            (every_one_a_rule && printing.functions.contains(&own))
                .then_some(Direct::Call(own, value))
        }
        HirType::Managed(ManagedType::Array(element)) => match element.as_ref() {
            HirType::Float { bits: 64 } => Some(Direct::Join("nts_array_join_num_bounded", value)),
            HirType::Managed(ManagedType::String) => {
                Some(Direct::Join("nts_array_join_str_bounded", value))
            }
            _ => None,
        },
        _ => None,
    }
}

/// Whether the runtime may print `operand` by joining its elements. This
/// printer can refuse past the string limit whatever the program's printers
/// do. An erased operand can reach it only where the program may make an
/// erased array or view ([`may_erase_a_joined_object`]).
pub(in crate::hir) fn may_print_joined_text(
    snapshot: &SemanticSnapshot,
    hierarchy: &Hierarchy,
    erased_joins: bool,
    func: &Func,
    operand: ValueId,
) -> bool {
    let mut represented = operand;
    while let OpKind::Erase { value, .. } = func.values[represented.0 as usize].kind {
        represented = value;
    }
    match &func.values[represented.0 as usize].ty {
        HirType::Erased => erased_joins,
        ty => joined_text_type(snapshot, hierarchy, ty) != JoinedText::None,
    }
}

/// An array implicitly converts its elements to strings. Only a join that
/// might reach a Symbol needs the generated Symbol `TypeError` path.
fn may_join_a_symbol(
    snapshot: &SemanticSnapshot,
    hierarchy: &Hierarchy,
    erased_arrays: bool,
    func: &Func,
    operand: ValueId,
) -> bool {
    let mut op = func.value(operand);
    while let OpKind::Erase { value, .. } = op.kind {
        op = func.value(value);
        if crate::hir::claims::is_claim(&op.kind) {
            return erased_arrays;
        }
    }
    let mut ty = &op.ty;
    let mut element = false;
    loop {
        match ty {
            HirType::Managed(ManagedType::Array(inner)) => {
                ty = inner;
                element = true;
            }
            HirType::PossiblyUndefined(inner) => ty = inner,
            HirType::Erased => return element || erased_arrays,
            HirType::Managed(ManagedType::Symbol) => return element,
            ty => return joined_text_type(snapshot, hierarchy, ty) == JoinedText::Array,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum JoinedText {
    None,
    View,
    Array,
}

/// Arrays can contain Symbols. Typed views join numeric elements and only
/// need to report exceeding the string limit.
fn joined_text_type(
    snapshot: &SemanticSnapshot,
    hierarchy: &Hierarchy,
    ty: &HirType,
) -> JoinedText {
    match ty {
        HirType::Managed(ManagedType::Array(_) | ManagedType::Template) => JoinedText::Array,
        HirType::Managed(ManagedType::View(_)) => JoinedText::View,
        HirType::Managed(ManagedType::Object(ty)) if !is_a_class(snapshot, hierarchy, *ty) => {
            JoinedText::Array
        }
        HirType::PossiblyUndefined(inner) => joined_text_type(snapshot, hierarchy, inner),
        _ => JoinedText::None,
    }
}

/// Whether the program can make an erased array or view, once for
/// the whole program: what `String(value)` of an erased value asks before it
/// keeps its test of the runtime's refusal ([`may_print_joined_text`]).
///
/// An erased value is made in one of three places, and every other operation
/// only moves one the program already holds (a load, a block parameter, a
/// call of the program's own function). It can reach the runtime printer when
/// - the program erases a value that may be joined ([`joined_text_type`]);
/// - a call outside the program answers one: a runtime helper answers erased
///   values it made unless its table says it never makes an array
///   (`runtime::erased_arrays`), and any other external, a native call or an
///   operation not known to move values may too;
/// - a host fills a parameter of a function it calls: a root, or a callback
///   the runtime was handed (`reachable::outside_callers`,
///   `reachable::callback_names`), unless the parameter is a class's
///   instance, which holds only what the program wrote into it.
///
/// It fails closed: an operation it does not know to move a value, that
/// answers an erased value or an object that may hold one, may make an array.
fn may_erase_a_joined_object(
    snapshot: &SemanticSnapshot,
    hierarchy: &Hierarchy,
    program: &Program,
) -> JoinedText {
    let outside: rustc_hash::FxHashSet<&str> = crate::hir::reachable::outside_callers(program)
        .into_iter()
        .chain(crate::hir::reachable::callback_names(program))
        .collect();
    let mut erased_view = false;
    let erased_array = program.funcs.iter().any(|func| {
        let from_a_host = outside.contains(func.name.as_str());
        func.values.iter().any(|op| match &op.kind {
            OpKind::Erase { value, .. } => {
                let joined = joined_text_type(snapshot, hierarchy, &func.values[value.0 as usize].ty);
                erased_view |= joined == JoinedText::View;
                joined == JoinedText::Array
            }
            OpKind::Call {
                callee: super::Callee::External(name),
                ..
            } => {
                may_hold_erased(&op.ty)
                    && crate::hir::runtime::erased_arrays(name)
                        != Some(crate::hir::runtime::ErasedArrays::NeverMakes)
            }
            // A class's instance holds only what the program's own code
            // wrote into it: a printer's or a method's receiver the runtime
            // hands back brings no erased value the program did not make.
            OpKind::Param(_) => {
                from_a_host
                    && may_hold_erased(&op.ty)
                    && !matches!(&op.ty, HirType::Managed(ManagedType::Object(ty)) if is_a_class(snapshot, hierarchy, *ty))
            }
            OpKind::Call {
                callee:
                    super::Callee::Direct(_)
                    | super::Callee::Virtual { .. }
                    | super::Callee::Closure { .. },
                ..
            }
            | OpKind::BlockParam(_)
            | OpKind::ArrayGet { .. }
            | OpKind::ArrayNew { .. }
            | OpKind::FieldGet { .. }
            | OpKind::SharedFieldGet { .. }
            | OpKind::OpenFieldGet { .. }
            | OpKind::GlobalGet(_)
            | OpKind::Retain(_)
            | OpKind::Unerase { .. }
            | OpKind::Convert(_)
            | OpKind::FieldView { .. }
            | OpKind::Optional { .. }
            | OpKind::OptionalPayload(_)
            | OpKind::ObjectNew { .. }
            | OpKind::ClosureStatic
            | OpKind::ConstNull
            | OpKind::ConstUndefined => false,
            _ => may_hold_erased(&op.ty),
        })
    });
    if erased_array {
        JoinedText::Array
    } else if erased_view {
        JoinedText::View
    } else {
        JoinedText::None
    }
}

/// Whether a value of a type may be, or hold, an erased value: an object's
/// fields are not read here, so any object may.
fn may_hold_erased(ty: &HirType) -> bool {
    match ty {
        HirType::Erased => true,
        HirType::PossiblyUndefined(inner) => may_hold_erased(inner),
        HirType::Managed(managed) => match managed {
            ManagedType::Object(_) => true,
            ManagedType::Array(element)
            | ManagedType::Promise(element)
            | ManagedType::Set(element)
            | ManagedType::View(element) => may_hold_erased(element),
            ManagedType::Map(key, value) | ManagedType::Table(key, value) => {
                may_hold_erased(key) || may_hold_erased(value)
            }
            _ => false,
        },
        _ => false,
    }
}

/// Whether a type is a class: what a value of it can be is the class and what
/// extends it, which a base chain answers. A provided error is one; an
/// interface or an object literal's type is not, being any object of its shape.
pub(super) fn is_a_class(snapshot: &SemanticSnapshot, hierarchy: &Hierarchy, ty: TypeId) -> bool {
    if hierarchy.provided_errors.contains_key(&ty) {
        return true;
    }
    snapshot
        .types
        .get(ty.0 as usize)
        .and_then(|record| record.symbol)
        .and_then(|symbol| snapshot.symbols.get(symbol.0 as usize))
        .is_some_and(|record| {
            record
                .flags
                .contains(nts_semantic_schema::SymbolFlags::CLASS)
        })
}

/// Resolve possible printer polls only after descriptor selection has seen
/// the actual program. Repeated as the refusal cascade removes callbacks;
/// before suspension and optimization can move or renumber recorded values.
pub(in crate::hir) fn settle_printer_checks(lowered: &mut Lowered) {
    if !lowered.arrivals.printer_checks.is_empty() {
        printed::retain_printers(&mut lowered.program);
        printed::settle_checks(
            &mut lowered.program,
            &mut lowered.arrivals.printer_checks,
            |_, _| false,
        );
    }
}
