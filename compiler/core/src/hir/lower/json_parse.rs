//! `JSON.parse(text)` written into a place of type `T`: a parser the compiler
//! generates for `T` (`docs/foundations/json.md`, "Reading").
//!
//! # One decision
//!
//! [`places`] gives a call the type of the place it is written into, before
//! anything lowers, and [`typed_parse`] is the only question after it: a call
//! whose own type says what the text must hold is a typed parse, and any other
//! builds the untyped tree. So nothing downstream casts a parse's result: the
//! call is an expression of type `T`, checked, and makes no cast face (#886).
//!
//! # The parser
//!
//! The runtime's scan (`runtime/c/nts_json.c`) checks the whole text first and
//! writes a *tape*; invalid text is a `SyntaxError` before any of `T` is read,
//! in V8's own words. Then one generated reader per type walks the tape and
//! builds the layout directly -- no intermediate tree:
//!
//! - an object reader records, for each declared key, where its **last**
//!   value is (a duplicate key takes the final value, and only that one is
//!   checked), then reads the fields in declaration order and builds the
//!   object; an undeclared key is skipped in one step, however deep;
//! - an array reader allocates its exact length, which the tape counted, and
//!   reads each element, and a dictionary's reads each entry;
//! - a scalar is a kind test and a runtime read, a set of literals a test of
//!   membership, and a union of several kinds a test of the value's own kind;
//! - an `any` or `unknown` member is the untyped tree of its value.
//!
//! A mismatch is a `TypeError` naming the JSON path (`$.rows[3].id: expected
//! a number, found a string`). A reader that meets one writes the message into
//! the parse's `failure` cell and answers null; its callers pass the null up,
//! and the boundary throws. So every throw is the boundary's, in the function
//! the program wrote, where its handlers and raising copies already are, and
//! the readers themselves never raise.
//!
//! The readers are ordinary HIR, so the number fields of `T` see a writer that
//! stores arbitrary doubles, and nothing narrows them on speculation.
//!
//! # Keys the program lists
//!
//! Where a program can see a parsed object's keys, the typed reader tests
//! the text's order on its ordinary key walk. A different order or an
//! undeclared key opens an ordered record on the parsed object. The object
//! still holds declared values in its typed slots. Readers of unobserved
//! objects emit the positions walk alone.

mod members;
mod observers;
pub(super) mod places;
mod plan;
mod record;
mod recursive;
mod spelling;
mod untyped;
pub(in crate::hir) use untyped::{is_open_json, reads_an_open_json};

use nts_diagnostics::Diagnostic;
use nts_semantic_schema::{NodeId, Origin, TypeId, TypeKind};

use super::{
    BinOp, Callee, Facts, FuncBuilder, HirType, LayoutCollector, Lowered, LoweringSnapshot,
    ManagedType, NO_FOREIGN, OpKind, Param, ParamShape, Shared, Terminator, ValueId,
};
use crate::hir::{ArrayFill, BlockId};
pub(super) use observers::{Observers, may_be_held_as};
use plan::{Literals, Member, Planning, Position, Read, Slot};
pub(super) use record::record_type;
use recursive::{Machine, WorkStack};
use std::sync::Arc;

const STRING: HirType = HirType::Managed(ManagedType::String);

/// Where the tape's first value is (`nts_json.c`'s `NTS_JSON_HEAD`), and how
/// wide every entry is.
const HEAD: f64 = 4.0;
const ENTRY: f64 = 3.0;

/// The status, the tape's first element, a [`Shape::Root`] reader leaves for a
/// mismatch. The scan leaves 1 for a text that is JSON.
const MISMATCHED: f64 = 2.0;

/// A dictionary whose entries are held as `value`.
fn table_of(value: &HirType) -> ManagedType {
    ManagedType::Table(Box::new(STRING), Box::new(value.clone()))
}

/// The tape's kinds (`nts_json.c`).
#[derive(Clone, Copy)]
enum Kind {
    Object = 1,
    Array = 2,
    String = 3,
    Number = 4,
    True = 5,
    False = 6,
    Null = 7,
}

/// The type the text of a typed parse is read as: the call's own, which
/// [`places`] wrote. `None` for a call that builds the untyped tree, and for
/// any other node.
pub(super) fn typed_parse(probe: &FuncBuilder<'_>, id: NodeId) -> Option<TypeId> {
    let site = probe.call_site(id)?;
    if !probe.is_json_parse(site.callee) {
        return None;
    }
    let target = *probe.snapshot.node_types.get(&id)?;
    (!matches!(
        probe.snapshot.types.get(target.0 as usize)?.kind,
        TypeKind::Any | TypeKind::Unknown
    ))
    .then_some(target)
}

/// An object type a literal could be, laid out as itself: not a class, not a
/// function, no index signature.
fn plain_object(probe: &FuncBuilder<'_>, ty: TypeId) -> bool {
    matches!(
        probe
            .snapshot
            .types
            .get(ty.0 as usize)
            .map(|record| &record.kind),
        Some(TypeKind::Object { .. })
    ) && probe.represent(ty) == Some(HirType::Managed(ManagedType::Object(ty)))
        && !super::assertions::is_nominal_class(probe, ty)
        && !probe.snapshot.index_signatures.contains_key(&ty)
}

/// A reader some boundary names: the function, and what it reads.
#[derive(Debug, Clone)]
pub(super) struct Reader {
    pub name: String,
    shape: Shape,
    site: NodeId,
}

#[derive(Debug, Clone)]
enum Shape {
    Object {
        ty: TypeId,
        members: Vec<Member>,
        /// The program can see the keys, so they are checked too.
        listed: bool,
    },
    Array {
        element: Slot,
        have: HirType,
    },
    Tuple {
        positions: Vec<Position>,
        have: HirType,
    },
    Table {
        element: Slot,
        have: HirType,
    },
    /// The whole text, where its value is no object of its own: a scalar, or
    /// one that may be `null`. It says a mismatch in the tape's status.
    Root {
        value: Slot,
        have: HirType,
    },
    /// The driver of a recursive reader and the opening step for a container.
    Recursive {
        root: Slot,
        have: HirType,
        machine: Arc<Machine>,
    },
    Open {
        machine: Arc<Machine>,
        step: usize,
    },
    /// A reader of values whose type the program does not name ([`untyped`]):
    /// of the text's, or of the one at an entry.
    Untyped {
        inner: bool,
    },
}

/// A reader's parameter.
fn json_param(name: &str, ty: &HirType, origin: &Origin) -> Param {
    Param {
        name: name.to_owned(),
        shape: ParamShape::Ordinary,
        ty: ty.clone(),
        origin: origin.clone(),
        known: Facts::TOP,
        written: None,
    }
}

#[derive(Clone, Copy)]
enum Keys {
    Ignore,
    LayoutOrder(BlockId),
    Record(ValueId),
}

/// What a reader reads from: the text, its tape, the entry, and the cell a
/// mismatch's message goes into.
#[derive(Clone, Copy)]
struct Reading {
    text: ValueId,
    tape: ValueId,
    failure: ValueId,
    /// What the reader answers for a mismatch: its own null.
    returns: ValueId,
    /// The whole text's reader, whose answer may be any value: the tape's
    /// status says that there was a mismatch.
    root: bool,
    stack: Option<WorkStack>,
}

impl Reader {
    pub(super) fn observed_layout(&self) -> Option<TypeId> {
        match &self.shape {
            Shape::Object {
                ty, listed: true, ..
            } => Some(*ty),
            Shape::Open { machine, step } => machine.observed_layout(*step),
            _ => None,
        }
    }
}

/// Build every reader the lowered bodies named, once each.
pub(super) fn lower_readers(
    layout_collector: &mut LayoutCollector,
    snapshot: &LoweringSnapshot<'_>,
    shared: &Shared,
    lowered: &mut Lowered,
    wanted: &mut std::collections::BTreeSet<usize>,
) {
    let mut made = rustc_hash::FxHashSet::default();
    for reader in std::mem::take(&mut lowered.arrivals.json_readers) {
        if !made.insert(reader.name.clone()) {
            continue;
        }
        let mut builder = shared.builder(
            snapshot,
            NO_FOREIGN.get_or_init(rustc_hash::FxHashMap::default),
            super::Copy::default(),
        );
        let func = builder.lower_json_reader(&reader);
        lowered.program.funcs.push(func);
        builder.harvest(wanted, &mut lowered.arrivals);
        layout_collector.collect(&mut lowered.program, builder.layouts.into_layouts());
    }
}

/// The keys of an object reader, as `nts_json_key_index` reads them: each one
/// unit of its length, then its units.
fn key_table(keys: impl Iterator<Item = Vec<u16>>) -> Vec<u16> {
    let mut table = Vec::new();
    for units in keys {
        table.push(u16::try_from(units.len()).unwrap_or(u16::MAX));
        table.extend(units);
    }
    table
}

impl FuncBuilder<'_> {
    /// `JSON.parse(text)` where a `T` is wanted: the text scanned whole, `T`'s
    /// reader called on it, and the boundary's two errors thrown here.
    pub(super) fn lower_typed_json_parse(
        &mut self,
        id: NodeId,
        arguments: &[NodeId],
        target: TypeId,
    ) -> Result<ValueId, Diagnostic> {
        let Some(have) = self.type_of(id) else {
            return Err(self.unsupported(
                id,
                &format!(
                    "`JSON.parse(text) as T` where T is `{}`, which has no representation",
                    super::describe(self.snapshot, target)
                ),
            ));
        };
        let (slot, plan) = match self.plan_json_read(id, target, &have) {
            Ok(slot) => slot,
            // A place that holds any value tells its kinds apart by itself.
            Err(_) if have == HirType::Erased || self.held_as_the_tree(target, &mut Vec::new()) => {
                let value = self.lower_untyped_json_parse(id, arguments)?;
                return if have == HirType::Erased {
                    Ok(value)
                } else {
                    self.read_narrowed_representation(id, value, have)
                };
            }
            Err(why) => {
                return Err(
                    self.unsupported(id, &format!("`JSON.parse(text) as T` where T is {why}"))
                );
            }
        };
        if slot.read == Read::Untyped {
            return self.lower_untyped_json_parse(id, arguments);
        }
        let text = self.text_to_parse(id, arguments)?;
        let tape = self.json_scanned(id, text)?;
        let origin = self.origin(id);
        let one = self.read_number(1.0, &origin);
        let failure = self.push(
            OpKind::ArrayNew {
                length: one,
                fill: ArrayFill::Filled,
                region: None,
            },
            HirType::Managed(ManagedType::Array(Box::new(STRING))),
            origin.clone(),
        );
        let (reader, ty, nulls) = self.name_json_read(id, slot, &have, plan);
        let head = self.read_number(HEAD, &origin);
        let read = self.push(
            OpKind::Call {
                callee: Callee::Direct(reader),
                args: vec![text, tape, head, failure],
                frame: None,
            },
            ty,
            origin.clone(),
        );
        let missing = if nulls {
            self.read_is_null(read, &origin)
        } else {
            let status = self.tape_at(tape, 0.0, &origin);
            self.read_is(status, MISMATCHED, &origin)
        };
        let (mismatched, matched) = (self.new_block(), self.new_block());
        self.read_branch(missing, mismatched, matched);
        self.switch_to(mismatched);
        self.throw_json_mismatch(id, target, failure)?;
        self.switch_to(matched);
        Ok(read)
    }

    fn plan_json_read(
        &mut self,
        id: NodeId,
        target: TypeId,
        have: &HirType,
    ) -> Result<(Slot, Planning), String> {
        let mut plan = Planning::default();
        let before = self.json_readers.len();
        let direct = self.read_plan(id, target, have, &mut plan);
        if !plan.cycle {
            return Ok((direct?, plan));
        }
        self.json_readers.truncate(before);
        let ty = self.json_type(target)?;
        let mut plan = Planning::for_machine(format!("JSON<{} as {have:?}>#jsonWalk", ty.0));
        let root = self.read_plan(id, target, have, &mut plan)?;
        Ok((root, plan))
    }

    fn name_json_read(
        &mut self,
        id: NodeId,
        slot: Slot,
        have: &HirType,
        plan: Planning,
    ) -> (String, HirType, bool) {
        if let Some(name) = plan.machine {
            let machine = Arc::new(Machine::new(plan.readers));
            self.request_json_reader(
                name.clone(),
                Shape::Recursive {
                    root: slot,
                    have: have.clone(),
                    machine: Arc::clone(&machine),
                },
                id,
            );
            for (step, reader) in machine.names().enumerate() {
                self.request_json_reader(
                    reader.to_owned(),
                    Shape::Open {
                        machine: Arc::clone(&machine),
                        step,
                    },
                    id,
                );
            }
            return (name, have.clone(), false);
        }
        let (reader, ty, nulls) = match (&slot.read, slot.null) {
            (Read::Object { reader, ty }, false) => {
                (reader.clone(), ManagedType::Object(*ty), true)
            }
            (Read::Array { reader, have }, false) => (
                reader.clone(),
                ManagedType::Array(Box::new(have.clone())),
                true,
            ),
            (Read::Table { reader, have }, false) => (reader.clone(), table_of(have), true),
            (
                Read::Tuple {
                    reader,
                    have: HirType::Managed(ty),
                },
                false,
            ) => (reader.clone(), ty.clone(), true),
            _ => {
                let reader = format!("JSON<{} as {have:?}>#jsonRead", slot.key());
                self.request_json_reader(
                    reader.clone(),
                    Shape::Root {
                        value: slot,
                        have: have.clone(),
                    },
                    id,
                );
                (reader, ManagedType::String, false)
            }
        };
        (
            reader,
            if nulls {
                HirType::Managed(ty)
            } else {
                have.clone()
            },
            nulls,
        )
    }

    /// The text a parse reads, where the arguments are one: a call with a
    /// reviver, or with no text, has none.
    fn parsed_text(&self, call: NodeId) -> Option<NodeId> {
        match self.arguments_of(call).as_slice() {
            [text] => Some(*text),
            [text, reviver] if self.is_a_written_absence(*reviver) => Some(*text),
            _ => None,
        }
    }

    /// The parsed text as a string: `ToString` of whatever is given.
    fn text_to_parse(&mut self, id: NodeId, arguments: &[NodeId]) -> Result<ValueId, Diagnostic> {
        let Some(text) = self.parsed_text(id) else {
            return Err(if arguments.len() == 2 {
                self.unsupported(id, "`JSON.parse` with a reviver")
            } else {
                self.unsupported(id, "`JSON.parse` of other than one or two arguments")
            });
        };
        let string = self
            .snapshot
            .node_types
            .get(&text)
            .is_some_and(|&ty| self.represent(ty) == Some(STRING) && !self.admits_absence(ty));
        if string {
            let argument = self.lower_expression(text)?;
            return self.coerce(argument, &STRING, text);
        }
        let value = self.lower_expecting(text, &HirType::Erased)?;
        self.as_implicit_string_at(id, text, value)
    }

    /// An open parser preserves the JSON kind for observations such as
    /// `typeof`. If this very SSA value is then read as a kind no JSON text
    /// writes, the mismatch belongs to that read.
    pub(super) fn check_open_json_read(
        &mut self,
        id: NodeId,
        value: ValueId,
        want: &HirType,
    ) -> Result<(), Diagnostic> {
        if !matches!(
            want,
            HirType::BigInt | HirType::Managed(ManagedType::BoxedBigInt | ManagedType::View(_))
        ) || !matches!(
            &self.values[value.0 as usize].kind,
            OpKind::Call { callee: Callee::Direct(name), .. } if name == untyped::READ
        ) {
            return Ok(());
        }
        let Some(target) = self
            .declared_type_of_a_read(id)
            .filter(|ty| matches!(self.snapshot.types[ty.0 as usize].kind, TypeKind::Union(_)))
        else {
            return Ok(());
        };
        let message = format!(
            "JSON.parse as {}: $: no JSON value has the representation required by this read",
            self.json_type_spelled(target)
        );
        self.throw_provided_error(id, "TypeError", &message)?;
        let unreachable = self.new_block();
        self.switch_to(unreachable);
        Ok(())
    }

    /// Valid JSON that is not a `T`: where, and what.
    fn throw_json_mismatch(
        &mut self,
        id: NodeId,
        target: TypeId,
        failure: ValueId,
    ) -> Result<(), Diagnostic> {
        let origin = self.origin(id);
        let zero = self.read_number(0.0, &origin);
        let detail = self.push(
            OpKind::ArrayGet {
                array: failure,
                index: zero,
                checked: true,
            },
            STRING,
            origin.clone(),
        );
        let prefix = self.push(
            OpKind::ConstString(
                format!("JSON.parse as {}: ", self.json_type_spelled(target)).into(),
            ),
            STRING,
            origin.clone(),
        );
        let message = self.checked_concat(id, prefix, detail)?;
        self.throw_provided_error_text(id, "TypeError", message)
    }

    /// The validated tape of the string `JSON.parse` reads.
    fn json_scanned(&mut self, id: NodeId, text: ValueId) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(id);
        let tape_ty = HirType::Managed(ManagedType::Array(Box::new(HirType::NUMBER)));
        let tape = self.runtime_call("nts_json_tape", vec![text], tape_ty, origin.clone());
        let status = self.tape_at(tape, 0.0, &origin);
        let valid = self.read_is(status, 1.0, &origin);
        let (invalid, scanned) = (self.new_block(), self.new_block());
        self.read_branch(valid, scanned, invalid);

        // Not JSON: V8's message for its first error.
        self.switch_to(invalid);
        let message = self.runtime_call(
            "nts_json_syntax_message",
            vec![text, tape],
            STRING,
            origin.clone(),
        );
        self.throw_provided_error_text(id, "SyntaxError", message)?;
        self.switch_to(scanned);
        Ok(tape)
    }

    fn request_json_reader(&mut self, name: String, shape: Shape, site: NodeId) {
        if !self.json_readers.iter().any(|reader| reader.name == name) {
            self.json_readers.push(Reader { name, shape, site });
        }
    }

    /// One reader's function: `(text, tape, at, failure) => value`, or null
    /// with the mismatch's message in `failure[0]`.
    fn lower_json_reader(&mut self, reader: &Reader) -> super::Func {
        let origin = self.origin(reader.site);
        let returns = match &reader.shape {
            Shape::Untyped { inner } => return self.lower_untyped_reader(reader, *inner),
            Shape::Object { ty, .. } => HirType::Managed(ManagedType::Object(*ty)),
            Shape::Array { have, .. } => {
                HirType::Managed(ManagedType::Array(Box::new(have.clone())))
            }
            Shape::Table { have, .. } => HirType::Managed(table_of(have)),
            Shape::Root { have, .. }
            | Shape::Tuple { have, .. }
            | Shape::Recursive { have, .. } => have.clone(),
            Shape::Open { machine, step } => machine.returns(*step),
        };
        let tape_ty = HirType::Managed(ManagedType::Array(Box::new(HirType::NUMBER)));
        let failure_ty = HirType::Managed(ManagedType::Array(Box::new(STRING)));
        let mut params = vec![
            json_param("text", &STRING, &origin),
            json_param("tape", &tape_ty, &origin),
            json_param("at", &HirType::NUMBER, &origin),
            json_param("failure", &failure_ty, &origin),
        ];
        let text = self.push(OpKind::Param(0), STRING, origin.clone());
        let tape = self.push(OpKind::Param(1), tape_ty, origin.clone());
        let at = self.push(OpKind::Param(2), HirType::NUMBER, origin.clone());
        let failure = self.push(OpKind::Param(3), failure_ty, origin.clone());
        let nothing = match returns {
            HirType::Bool => OpKind::ConstBool(false),
            HirType::Float { .. } => OpKind::ConstFloat(0.0),
            _ => OpKind::ConstNull,
        };
        let returns_null = self.push(nothing, returns.clone(), origin.clone());
        let context = Reading {
            text,
            tape,
            failure,
            returns: returns_null,
            root: matches!(reader.shape, Shape::Root { .. } | Shape::Recursive { .. }),
            stack: if matches!(reader.shape, Shape::Open { .. }) {
                Some(self.json_stack_params(&mut params, &origin))
            } else {
                None
            },
        };
        let value = match &reader.shape {
            Shape::Object {
                ty,
                members,
                listed,
            } => {
                // A write of an optional member records that it is there, in a
                // bit its layout gives it. The plan has laid the type out.
                let _ = self.layout_of(reader.site, *ty);
                self.read_object_body(context, at, *ty, (members, *listed), &origin)
            }
            Shape::Table { element, have } => {
                self.read_table_body(context, at, element, have, &origin)
            }
            Shape::Root { value, have } => self.read_value(context, at, value, have, &origin),
            Shape::Untyped { .. } => returns_null,
            Shape::Array { element, have } => {
                self.read_array_body(context, at, element, have, &returns, &origin)
            }
            Shape::Tuple { positions, have } => {
                if let HirType::Managed(ManagedType::Object(ty)) = have {
                    let _ = self.layout_of(reader.site, *ty);
                }
                self.read_tuple_body(context, at, positions, have, &origin)
            }
            Shape::Recursive {
                root,
                have,
                machine,
            } => self.read_recursive(context, at, (root, have), machine, reader.site, &origin),
            Shape::Open { machine, step } => {
                self.open_recursive(context, at, machine, *step, reader.site, &origin)
            }
        };
        self.terminate(Terminator::Return(Some(value)));
        self.finish(reader.name.clone(), params, returns, origin, false)
    }

    /// Find each declared key's last value, then read the members in
    /// declaration order into a new object. `listed` checks the keys too.
    fn read_object_body(
        &mut self,
        context: Reading,
        at: ValueId,
        ty: TypeId,
        (members, listed): (&[Member], bool),
        origin: &Origin,
    ) -> ValueId {
        let (object, found, zero) =
            self.open_json_object(context, (at, ty), members, listed, origin);
        self.read_members((context, zero), object, members, &found, origin);
        object
    }

    fn read_object_positions(
        &mut self,
        context: Reading,
        at: ValueId,
        members: &[Member],
        key_mode: Keys,
        origin: &Origin,
    ) -> (Vec<ValueId>, ValueId) {
        let different = match key_mode {
            Keys::LayoutOrder(target) => Some(target),
            Keys::Ignore | Keys::Record(_) => None,
        };
        self.expect_json_object(context, at, origin);
        let end = self.tape_entry(context.tape, at, 1.0, origin);
        let first = self.read_add(at, ENTRY, origin);
        let minus_one = self.read_number(-1.0, origin);
        let zero = self.read_number(0.0, origin);
        // head(j, expect, where of each member)
        let head = self.new_block();
        let head_j = self.push_block_param(head, HirType::NUMBER, origin.clone());
        let head_expect = self.push_block_param(head, HirType::NUMBER, origin.clone());
        let head_found: Vec<ValueId> = members
            .iter()
            .map(|_| self.push_block_param(head, HirType::NUMBER, origin.clone()))
            .collect();
        // The field of the last key met, where the order is checked.
        let head_last =
            different.map(|_| self.push_block_param(head, HirType::NUMBER, origin.clone()));
        let mut args = vec![first, zero];
        args.extend(members.iter().map(|_| minus_one));
        args.extend(head_last.map(|_| minus_one));
        self.read_jump(head, args);

        self.switch_to(head);
        let more = self.read_compare(BinOp::Lt, head_j, end, origin);
        let (member_block, done) = (self.new_block(), self.new_block());
        self.read_branch(more, member_block, done);

        // member: which declared key this is, and its value's entry.
        self.switch_to(member_block);
        let ordinal = self.json_key_ordinal(context, members, (head_j, head_expect), origin);
        let value_at = self.read_add(head_j, ENTRY, origin);
        let next = self.tape_next(context.tape, value_at, origin);
        for (index, member) in members.iter().enumerate() {
            let ordinal_of = f64::from(u32::try_from(index).unwrap_or(u32::MAX));
            let this = self.read_number(ordinal_of, origin);
            let is = self.read_compare(BinOp::Eq, ordinal, this, origin);
            let (matched, otherwise) = (self.new_block(), self.new_block());
            self.read_branch(is, matched, otherwise);
            self.switch_to(matched);
            let last = head_last.zip(different).map(|(last, different)| {
                self.read_key_order(different, member, (head_found[index], last), origin)
            });
            if let Keys::Record(record) = key_mode {
                let declared = self.push(OpKind::ConstUndefined, HirType::Erased, origin.clone());
                self.insert_json_entry(context, head_j, record, &record_type(), declared, origin);
            }
            let expect = self.read_number(ordinal_of + 1.0, origin);
            let mut args = vec![next, expect];
            args.extend(
                head_found
                    .iter()
                    .enumerate()
                    .map(|(other, found)| if other == index { value_at } else { *found }),
            );
            args.extend(last);
            self.read_jump(head, args);
            self.switch_to(otherwise);
        }
        if let Some(different) = different {
            self.read_jump(different, Vec::new());
        } else {
            if let Keys::Record(record) = key_mode {
                let value = self.read_untyped_at((context.text, context.tape), value_at, origin);
                self.insert_json_entry(context, head_j, record, &record_type(), value, origin);
            }
            let mut args = vec![next, head_expect];
            args.extend(head_found.iter().copied());
            self.read_jump(head, args);
        }

        // done: every required member there, then each read in order.
        self.switch_to(done);
        self.read_required((context, at, zero), members, &head_found, origin);
        if let Some(different) = different {
            self.check_layout_presence(different, (members, &head_found), zero, origin);
        }
        (head_found, zero)
    }

    fn json_key_ordinal(
        &mut self,
        context: Reading,
        members: &[Member],
        (head_j, head_expect): (ValueId, ValueId),
        origin: &Origin,
    ) -> ValueId {
        let keys = self.push(
            OpKind::ConstString(nts_semantic_schema::JsText::from_utf16(key_table(
                members
                    .iter()
                    .map(|member| member.key.encode_utf16().collect()),
            ))),
            STRING,
            origin.clone(),
        );
        self.runtime_call(
            "nts_json_key_index",
            vec![context.text, context.tape, head_j, keys, head_expect],
            HirType::NUMBER,
            origin.clone(),
        )
    }

    /// A declaration that admits undefined may be absent from the text.
    /// Its ordinary layout's observers assume the key is present.
    fn check_layout_presence(
        &mut self,
        different: BlockId,
        (members, found): (&[Member], &[ValueId]),
        zero: ValueId,
        origin: &Origin,
    ) {
        for (member, position) in members.iter().zip(found) {
            if member.layout_requires_key {
                let absent = self.read_compare(BinOp::Lt, *position, zero, origin);
                let present = self.new_block();
                self.read_branch(absent, different, present);
                self.switch_to(present);
            }
        }
    }

    fn expect_json_object(&mut self, context: Reading, at: ValueId, origin: &Origin) {
        let kind = self.tape_entry(context.tape, at, 0.0, origin);
        let is_object = self.read_is(kind, f64::from(Kind::Object as i32), origin);
        let (walk, wrong) = (self.new_block(), self.new_block());
        self.read_branch(is_object, walk, wrong);
        self.switch_to(wrong);
        self.read_fail(context, at, "an object", origin);

        self.switch_to(walk);
    }

    /// Test that every member that may not be left out was found.
    fn read_required(
        &mut self,
        (context, at, zero): (Reading, ValueId, ValueId),
        members: &[Member],
        found: &[ValueId],
        origin: &Origin,
    ) {
        for (member, found) in members.iter().zip(found) {
            if !member.required {
                continue;
            }
            let absent = self.read_compare(BinOp::Lt, *found, zero, origin);
            let (missing, present) = (self.new_block(), self.new_block());
            self.read_branch(absent, missing, present);
            self.switch_to(missing);
            self.read_missing(context, at, &member.key, origin);
            self.switch_to(present);
        }
    }

    /// A new object of type `ty`, each member read where it was found.
    fn read_members(
        &mut self,
        (context, zero): (Reading, ValueId),
        object: ValueId,
        members: &[Member],
        found: &[ValueId],
        origin: &Origin,
    ) {
        for (member, found) in members.iter().zip(found) {
            let after = self.new_block();
            if !member.required {
                let absent = self.read_compare(BinOp::Lt, *found, zero, origin);
                let present = self.new_block();
                self.read_branch(absent, after, present);
                self.switch_to(present);
            }
            let value = self.read_value(context, *found, &member.slot, &member.ty, origin);
            self.field_set(object, member.field, value, origin);
            self.read_jump(after, Vec::new());
            self.switch_to(after);
        }
    }

    /// Test, in a type whose keys the program lists, that `member`'s key comes
    /// where the layout lists it; the field of the last key met by then. A
    /// repeated key keeps the place it was first met in, and one spelled as an
    /// array index is listed before the others wherever it stands.
    fn read_key_order(
        &mut self,
        different: BlockId,
        member: &Member,
        (found, last): (ValueId, ValueId),
        origin: &Origin,
    ) -> ValueId {
        if super::own_keys::is_array_index(&member.key) {
            return last;
        }
        let zero = self.read_number(0.0, origin);
        let field = self.read_number(f64::from(member.field), origin);
        let (first, met) = (self.new_block(), self.new_block());
        let after = self.push_block_param(met, HirType::NUMBER, origin.clone());
        let new = self.read_compare(BinOp::Lt, found, zero, origin);
        let repeated = self.new_block();
        self.read_branch(new, first, repeated);
        self.switch_to(repeated);
        self.read_jump(met, vec![last]);
        self.switch_to(first);
        let late = self.read_compare(BinOp::Lt, field, last, origin);
        let right = self.new_block();
        self.read_branch(late, different, right);
        self.switch_to(right);
        self.read_jump(met, vec![field]);
        self.switch_to(met);
        after
    }

    /// A dictionary's entries, each read and set in the text's order.
    fn read_table_body(
        &mut self,
        context: Reading,
        at: ValueId,
        element: &Slot,
        have: &HirType,
        origin: &Origin,
    ) -> ValueId {
        let kind = self.tape_entry(context.tape, at, 0.0, origin);
        let is_object = self.read_is(kind, f64::from(Kind::Object as i32), origin);
        let (walk, wrong) = (self.new_block(), self.new_block());
        self.read_branch(is_object, walk, wrong);
        self.switch_to(wrong);
        self.read_fail(context, at, "an object", origin);

        self.switch_to(walk);
        let end = self.tape_entry(context.tape, at, 1.0, origin);
        let ty = HirType::Managed(table_of(have));
        let table = self.new_json_table(ty.clone(), origin);
        let first = self.read_add(at, ENTRY, origin);
        let head = self.new_block();
        let cursor = self.push_block_param(head, HirType::NUMBER, origin.clone());
        self.read_jump(head, vec![first]);
        self.switch_to(head);
        let more = self.read_compare(BinOp::Lt, cursor, end, origin);
        let (body, done) = (self.new_block(), self.new_block());
        self.read_branch(more, body, done);
        self.switch_to(body);
        let value_at = self.read_add(cursor, ENTRY, origin);
        // Entries are stored with their tags, whatever type they are read at.
        let value = self.read_value(context, value_at, element, &HirType::Erased, origin);
        self.insert_json_entry(context, cursor, table, &ty, value, origin);
        let next = self.tape_next(context.tape, value_at, origin);
        self.read_jump(head, vec![next]);
        self.switch_to(done);
        table
    }

    fn insert_json_entry(
        &mut self,
        context: Reading,
        cursor: ValueId,
        table: ValueId,
        ty: &HirType,
        value: ValueId,
        origin: &Origin,
    ) {
        let key = self.runtime_call(
            "nts_json_string",
            vec![context.text, context.tape, cursor],
            STRING,
            origin.clone(),
        );
        let key = self.read_hold(key, &HirType::Erased, origin);
        self.keyed_call(
            "nts_map_set",
            ty,
            vec![table, key, value],
            HirType::Void,
            origin.clone(),
        );
    }

    /// An array's elements, each read into an array of exactly their count.
    fn read_array_body(
        &mut self,
        context: Reading,
        at: ValueId,
        element: &Slot,
        have: &HirType,
        returns: &HirType,
        origin: &Origin,
    ) -> ValueId {
        let kind = self.tape_entry(context.tape, at, 0.0, origin);
        let is_array = self.read_is(kind, f64::from(Kind::Array as i32), origin);
        let (walk, wrong) = (self.new_block(), self.new_block());
        self.read_branch(is_array, walk, wrong);
        self.switch_to(wrong);
        self.read_fail(context, at, "an array", origin);

        self.switch_to(walk);
        let count = self.tape_entry(context.tape, at, 2.0, origin);
        let array = self.push(
            OpKind::ArrayNew {
                length: count,
                fill: ArrayFill::Filled,
                region: None,
            },
            returns.clone(),
            origin.clone(),
        );
        let zero = self.read_number(0.0, origin);
        let first = self.read_add(at, ENTRY, origin);
        let head = self.new_block();
        let head_i = self.push_block_param(head, HirType::NUMBER, origin.clone());
        let head_j = self.push_block_param(head, HirType::NUMBER, origin.clone());
        self.read_jump(head, vec![zero, first]);
        self.switch_to(head);
        let more = self.read_compare(BinOp::Lt, head_i, count, origin);
        let (body, done) = (self.new_block(), self.new_block());
        self.read_branch(more, body, done);
        self.switch_to(body);
        let value = self.read_value(context, head_j, element, have, origin);
        self.push(
            OpKind::ArraySet {
                array,
                index: head_i,
                value,
                checked: false,
            },
            HirType::Void,
            origin.clone(),
        );
        let next = self.tape_next(context.tape, head_j, origin);
        let after = self.read_add(head_i, 1.0, origin);
        self.read_jump(head, vec![after, next]);
        self.switch_to(done);
        array
    }

    /// The value at entry `at`, read as `slot` says and held as `want`, in
    /// the block the builder is left in; a mismatch returns the reader's null.
    fn read_value(
        &mut self,
        context: Reading,
        at: ValueId,
        slot: &Slot,
        want: &HirType,
        origin: &Origin,
    ) -> ValueId {
        let join = self.new_block();
        let joined = self.push_block_param(join, want.clone(), origin.clone());
        let kind = self.tape_entry(context.tape, at, 0.0, origin);
        if slot.null {
            let is_null = self.read_is(kind, f64::from(Kind::Null as i32), origin);
            let (null, other) = (self.new_block(), self.new_block());
            self.read_branch(is_null, null, other);
            self.switch_to(null);
            let null = self.push(OpKind::ConstNull, want.clone(), origin.clone());
            self.read_jump(join, vec![null]);
            self.switch_to(other);
        }
        let expected = slot.expected();
        match &slot.read {
            Read::Null => self.read_fail(context, at, &expected, origin),
            Read::OneOf(reads) => {
                for read in reads {
                    let is = self.read_is_kind(kind, read, origin);
                    let (this, other) = (self.new_block(), self.new_block());
                    self.read_branch(is, this, other);
                    self.switch_to(this);
                    let value = self.read_one(context, (at, kind), read, &expected, origin);
                    let held = self.read_hold(value, want, origin);
                    self.read_jump(join, vec![held]);
                    self.switch_to(other);
                }
                self.read_fail(context, at, &expected, origin);
            }
            read => {
                let value = self.read_one(context, (at, kind), read, &expected, origin);
                let held = self.read_hold(value, want, origin);
                self.read_jump(join, vec![held]);
            }
        }
        self.switch_to(join);
        joined
    }

    /// Whether a value of this `kind` is one `read` reads.
    fn read_is_kind(&mut self, kind: ValueId, read: &Read, origin: &Origin) -> ValueId {
        let kinds: &[Kind] = match read {
            Read::Number | Read::Literals(Literals::Numbers(_)) => &[Kind::Number],
            Read::String | Read::Literals(Literals::Strings(_)) => &[Kind::String],
            Read::Literals(Literals::Truth(true)) => &[Kind::True],
            Read::Literals(Literals::Truth(false)) => &[Kind::False],
            Read::Bool => &[Kind::True, Kind::False],
            Read::Object { .. } | Read::Table { .. } | Read::Tagged { .. } => &[Kind::Object],
            Read::Array { .. } | Read::Tuple { .. } => &[Kind::Array],
            Read::Container => &[Kind::Object, Kind::Array],
            Read::Null | Read::Untyped | Read::OneOf(_) => &[Kind::Null],
        };
        let mut is = self.read_is(kind, f64::from(kinds[0] as i32), origin);
        for other in &kinds[1..] {
            let other = self.read_is(kind, f64::from(*other as i32), origin);
            is = self.push(
                OpKind::Binary {
                    op: BinOp::BitOr,
                    lhs: is,
                    rhs: other,
                },
                HirType::Bool,
                origin.clone(),
            );
        }
        is
    }

    /// The value at `at`, of tape kind `kind`, read as `read` says, in the
    /// block the builder is left in.
    fn read_one(
        &mut self,
        context: Reading,
        (at, kind): (ValueId, ValueId),
        read: &Read,
        expected: &str,
        origin: &Origin,
    ) -> ValueId {
        match read {
            Read::Number | Read::String => {
                let (want_kind, helper, ty) = if *read == Read::Number {
                    (Kind::Number, "nts_json_number", HirType::NUMBER)
                } else {
                    (Kind::String, "nts_json_string", STRING)
                };
                self.read_only(context, (at, kind), want_kind, expected, origin);
                self.runtime_call(
                    helper,
                    vec![context.text, context.tape, at],
                    ty,
                    origin.clone(),
                )
            }
            Read::Bool => {
                let truth = self.new_block();
                let truth_value = self.push_block_param(truth, HirType::Bool, origin.clone());
                let is_true = self.read_is(kind, f64::from(Kind::True as i32), origin);
                let (yes, not_true) = (self.new_block(), self.new_block());
                self.read_branch(is_true, yes, not_true);
                self.switch_to(yes);
                let t = self.push(OpKind::ConstBool(true), HirType::Bool, origin.clone());
                self.read_jump(truth, vec![t]);
                self.switch_to(not_true);
                self.read_only(context, (at, kind), Kind::False, expected, origin);
                let f = self.push(OpKind::ConstBool(false), HirType::Bool, origin.clone());
                self.read_jump(truth, vec![f]);
                self.switch_to(truth);
                truth_value
            }
            Read::Literals(values) => {
                self.read_literal(context, (at, kind), values, expected, origin)
            }
            Read::Container => {
                let is = self.read_is_kind(kind, read, origin);
                let (good, bad) = (self.new_block(), self.new_block());
                self.read_branch(is, good, bad);
                self.switch_to(bad);
                self.read_fail(context, at, expected, origin);
                self.switch_to(good);
                self.read_untyped_at((context.text, context.tape), at, origin)
            }
            Read::Null | Read::Untyped | Read::OneOf(_) => {
                self.read_untyped_at((context.text, context.tape), at, origin)
            }
            Read::Object { reader, ty } => {
                let ty = HirType::Managed(ManagedType::Object(*ty));
                self.read_nested(context, at, reader, ty, origin)
            }
            Read::Array { reader, have } => {
                let ty = HirType::Managed(ManagedType::Array(Box::new(have.clone())));
                self.read_nested(context, at, reader, ty, origin)
            }
            Read::Table { reader, have } => {
                let ty = HirType::Managed(table_of(have));
                self.read_nested(context, at, reader, ty, origin)
            }
            Read::Tuple { reader, have } => {
                self.read_nested(context, at, reader, have.clone(), origin)
            }
            Read::Tagged { key, arms } => {
                self.read_tagged(context, (at, kind), key, arms, expected, origin)
            }
        }
    }

    /// Go on where the value at `at` is of kind `wanted`; any other is a
    /// mismatch.
    fn read_only(
        &mut self,
        context: Reading,
        (at, kind): (ValueId, ValueId),
        wanted: Kind,
        expected: &str,
        origin: &Origin,
    ) {
        let is = self.read_is(kind, f64::from(wanted as i32), origin);
        let (good, bad) = (self.new_block(), self.new_block());
        self.read_branch(is, good, bad);
        self.switch_to(bad);
        self.read_fail(context, at, expected, origin);
        self.switch_to(good);
    }

    /// The value at `at` where it is one of `values`. A string is compared in
    /// the text, and the program's own constant is the answer: nothing is
    /// copied out.
    fn read_literal(
        &mut self,
        context: Reading,
        (at, kind): (ValueId, ValueId),
        values: &Literals,
        expected: &str,
        origin: &Origin,
    ) -> ValueId {
        let strings = match values {
            Literals::Truth(value) => {
                let wanted = if *value { Kind::True } else { Kind::False };
                self.read_only(context, (at, kind), wanted, expected, origin);
                return self.push(OpKind::ConstBool(*value), HirType::Bool, origin.clone());
            }
            Literals::Numbers(numbers) => {
                self.read_only(context, (at, kind), Kind::Number, expected, origin);
                let number = self.runtime_call(
                    "nts_json_number",
                    vec![context.text, context.tape, at],
                    HirType::NUMBER,
                    origin.clone(),
                );
                let found = self.new_block();
                for value in numbers {
                    let is = self.read_is(number, value.0, origin);
                    let other = self.new_block();
                    self.read_branch(is, found, other);
                    self.switch_to(other);
                }
                self.read_fail(context, at, expected, origin);
                self.switch_to(found);
                return number;
            }
            Literals::Strings(strings) => strings,
        };
        self.read_only(context, (at, kind), Kind::String, expected, origin);
        let table = self.push(
            OpKind::ConstString(nts_semantic_schema::JsText::from_utf16(key_table(
                strings.iter().map(|text| text.encode_utf16().collect()),
            ))),
            STRING,
            origin.clone(),
        );
        let hint = self.read_number(-1.0, origin);
        let which = self.runtime_call(
            "nts_json_key_index",
            vec![context.text, context.tape, at, table, hint],
            HirType::NUMBER,
            origin.clone(),
        );
        let found = self.new_block();
        let value = self.push_block_param(found, STRING, origin.clone());
        for (index, text) in (0_u32..).zip(strings) {
            let is = self.read_is(which, f64::from(index), origin);
            let (this, other) = (self.new_block(), self.new_block());
            self.read_branch(is, this, other);
            self.switch_to(this);
            let text = self.push(OpKind::ConstString(text.clone()), STRING, origin.clone());
            self.read_jump(found, vec![text]);
            self.switch_to(other);
        }
        self.read_fail(context, at, expected, origin);
        self.switch_to(found);
        value
    }

    /// A nested reader's value, or this reader's null where it answered one.
    fn read_nested(
        &mut self,
        context: Reading,
        at: ValueId,
        reader: &str,
        ty: HirType,
        origin: &Origin,
    ) -> ValueId {
        let mut args = vec![context.text, context.tape, at, context.failure];
        if let Some(stack) = context.stack {
            args.extend(stack.arguments());
        }
        let value = self.push(
            OpKind::Call {
                callee: Callee::Direct(reader.to_owned()),
                args,
                frame: None,
            },
            ty,
            origin.clone(),
        );
        let failed = self.read_is_null(value, origin);
        let (passed, up) = (self.new_block(), self.new_block());
        self.read_branch(failed, up, passed);
        self.switch_to(up);
        self.read_give_up(context, origin);
        self.switch_to(passed);
        value
    }

    /// `value` in a slot of `want`: as it is, or erased for an optional or
    /// mixed member.
    fn read_hold(&mut self, value: ValueId, want: &HirType, origin: &Origin) -> ValueId {
        let have = self.values[value.0 as usize].ty.clone();
        if have == *want {
            return value;
        }
        match want {
            HirType::Erased => self.push(
                OpKind::Erase {
                    value,
                    absent: crate::hir::Absent::Impossible,
                    slots: crate::hir::Absent::Impossible,
                },
                HirType::Erased,
                origin.clone(),
            ),
            HirType::Float { .. } | HirType::Int { .. } => {
                self.push(OpKind::Convert(value), want.clone(), origin.clone())
            }
            _ => value,
        }
    }

    /// `message` into the parse's `failure` cell.
    /// Every reader receives the same one-element array allocated by the
    /// parse, so writing index zero cannot grow it.
    fn read_store_failure(&mut self, context: Reading, message: ValueId, origin: &Origin) {
        let zero = self.read_number(0.0, origin);
        self.push(
            OpKind::ArraySet {
                array: context.failure,
                index: zero,
                value: message,
                checked: false,
            },
            HirType::Void,
            origin.clone(),
        );
    }

    /// A mismatch at entry `at`: the message stored, and the reader's null
    /// returned. Leaves the builder in no block.
    fn read_fail(&mut self, context: Reading, at: ValueId, expected: &str, origin: &Origin) {
        let expected = self.push(
            OpKind::ConstString(expected.to_owned().into()),
            STRING,
            origin.clone(),
        );
        let message = self.runtime_call(
            "nts_json_mismatch",
            vec![context.text, context.tape, at, expected],
            STRING,
            origin.clone(),
        );
        self.read_store_failure(context, message, origin);
        self.read_give_up(context, origin);
    }

    /// Return from a reader whose value has a mismatch, its message stored.
    fn read_give_up(&mut self, context: Reading, origin: &Origin) {
        if context.root {
            let zero = self.read_number(0.0, origin);
            let mismatched = self.read_number(MISMATCHED, origin);
            self.push(
                OpKind::ArraySet {
                    array: context.tape,
                    index: zero,
                    value: mismatched,
                    checked: false,
                },
                HirType::Void,
                origin.clone(),
            );
        }
        self.terminate(Terminator::Return(Some(context.returns)));
    }

    /// The entry after the value at `at`: a container's end, or the next
    /// three.
    fn tape_next(&mut self, tape: ValueId, at: ValueId, origin: &Origin) -> ValueId {
        let kind = self.tape_entry(tape, at, 0.0, origin);
        // Objects and arrays are the kinds below 2.5.
        let bound = self.read_number(f64::from(Kind::Array as i32) + 0.5, origin);
        let container = self.read_compare(BinOp::Lt, kind, bound, origin);
        let join = self.new_block();
        let joined = self.push_block_param(join, HirType::NUMBER, origin.clone());
        let (skip, step) = (self.new_block(), self.new_block());
        self.read_branch(container, skip, step);
        self.switch_to(skip);
        let end = self.tape_entry(tape, at, 1.0, origin);
        self.read_jump(join, vec![end]);
        self.switch_to(step);
        let after = self.read_add(at, ENTRY, origin);
        self.read_jump(join, vec![after]);
        self.switch_to(join);
        joined
    }

    fn tape_at(&mut self, tape: ValueId, index: f64, origin: &Origin) -> ValueId {
        let index = self.read_number(index, origin);
        self.push(
            OpKind::ArrayGet {
                array: tape,
                index,
                checked: true,
            },
            HirType::NUMBER,
            origin.clone(),
        )
    }

    /// `tape[at + offset]`.
    fn tape_entry(&mut self, tape: ValueId, at: ValueId, offset: f64, origin: &Origin) -> ValueId {
        let index = if offset == 0.0 {
            at
        } else {
            self.read_add(at, offset, origin)
        };
        self.push(
            OpKind::ArrayGet {
                array: tape,
                index,
                checked: true,
            },
            HirType::NUMBER,
            origin.clone(),
        )
    }

    fn read_is(&mut self, value: ValueId, wanted: f64, origin: &Origin) -> ValueId {
        let wanted = self.read_number(wanted, origin);
        self.read_compare(BinOp::Eq, value, wanted, origin)
    }

    fn read_is_null(&mut self, value: ValueId, origin: &Origin) -> ValueId {
        let ty = self.values[value.0 as usize].ty.clone();
        let null = self.push(OpKind::ConstNull, ty, origin.clone());
        self.read_compare(BinOp::Eq, value, null, origin)
    }

    fn read_compare(&mut self, op: BinOp, lhs: ValueId, rhs: ValueId, origin: &Origin) -> ValueId {
        self.push(
            OpKind::Binary { op, lhs, rhs },
            HirType::Bool,
            origin.clone(),
        )
    }

    fn read_number(&mut self, value: f64, origin: &Origin) -> ValueId {
        self.push(OpKind::ConstFloat(value), HirType::NUMBER, origin.clone())
    }

    fn read_add(&mut self, lhs: ValueId, rhs: f64, origin: &Origin) -> ValueId {
        let rhs = self.read_number(rhs, origin);
        self.push(
            OpKind::Binary {
                op: BinOp::Add,
                lhs,
                rhs,
            },
            HirType::NUMBER,
            origin.clone(),
        )
    }

    fn read_branch(
        &mut self,
        cond: ValueId,
        then_target: super::BlockId,
        else_target: super::BlockId,
    ) {
        self.terminate(Terminator::Branch {
            cond,
            then_target,
            then_args: Vec::new(),
            else_target,
            else_args: Vec::new(),
        });
    }

    fn read_jump(&mut self, target: super::BlockId, args: Vec<ValueId>) {
        self.terminate(Terminator::Jump { target, args });
    }
}
