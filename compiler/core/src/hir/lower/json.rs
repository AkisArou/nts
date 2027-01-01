//! `JSON.stringify(x)` where the program states `x`'s type: a writer the
//! compiler generates for that type, as ordinary HIR, so every backend gets it
//! without a backend change (`docs/foundations/json.md`).
//!
//! The specification's `SerializeJSONProperty` asks of each value what it is,
//! at run time. A typed program has already answered: a `number` field is
//! written as digits, a `string` field is quoted, an object field is its own
//! type's writer. So each type gets one function, `(out, value) => out`, that
//! appends the value's text to `out` -- the keys as constants the compiler
//! quoted, `{"id":` and `,"name":`, and each member by its type's rule. A
//! nested object is a call to its type's writer, an array a loop over its
//! element's. `rc` and `destinations` then make each concatenation an append
//! in place (`nts_str_append_number`, `nts_str_append_json_quoted`), so the
//! output is one string written once.
//!
//! - **A number** is its shortest digits (`Number::toString`, which already
//!   writes `-0` as `0`), and `null` where it is not finite.
//! - **A string** is quoted by [`QUOTE`]: the runtime's escape kernel on C,
//!   LLVM and the JVM, or a generated loop over its code units.
//! - **A reference that may be `null`** writes `null` for one.
//! - **Absent or `undefined` members** are omitted from an object; an
//!   `undefined` array element writes `null`. Optional members keep presence,
//!   and erased values keep tags, so `null` remains distinct.
//! - **An object's members** are its own enumerable string keys, in the order
//!   `Object.keys` answers them ([`FuncBuilder::enumerable_fields`] and
//!   `property_order`): array-index keys ascending, then the layout's order,
//!   which is the order the program's literals write. A method is a function,
//!   which JSON omits, and so is a function-typed field.
//!
//! **Refused by name, each because its answer is not a fact of the type:**
//!
//! - a type whose literals write its keys in more than one order
//!   (`WrittenOrders::disputed`): an object's keys are in insertion order, and
//!   the layout holds one order;
//! - an optional property that may be added later, or a property the program
//!   deletes, unless it is the last key: a key added goes last
//!   ([`FuncBuilder::keys_in_layout_order`]);
//! - a reference whose one null pointer would stand for both `null` and
//!   `undefined`;
//! - `toJSON` and a getter, which are calls, and with them a `Date`; a
//!   replacer, and an indent whose type is not a number or a string; typed
//!   arrays.
//!
//! What a type leaves open is written by a walk ([`walk`]) that asks the value:
//! an erased value, and a recursive type, whose cycles it finds. There, what
//! is refused above stops by name when it is met.
//!
//! The writer is specialized by checker type. Two types sharing a layout can
//! give a null pointer different meanings (`string | null` and `string`), so
//! a writer's null tests come from its type's properties. A fixed numeric gap
//! can also specialize the writer by depth ([`indent`]).
//!
//! **Known gap, shared with `Object.keys`:** a literal with a spread or a
//! computed key says nothing about its order (`literal_field_names`), so an
//! object built that way in a different order than the layout's is written in
//! the layout's, as `Object.keys` answers it.

use std::fmt::Write as _;

use nts_diagnostics::Diagnostic;
use nts_semantic_schema::{NodeId, Origin, TypeId};

mod indent;
mod plan;
mod quote;
mod walk;

use crate::hir::tags;
use indent::{Gap, Indent, Specialization};

use super::{
    Absent, BinOp, Callee, Enumerated, Facts, FuncBuilder, HirType, Layout, LayoutCollector,
    Lowered, LoweringSnapshot, ManagedType, NO_FOREIGN, OpKind, Param, ParamShape, Shared,
    Terminator, ValueId,
};

const STRING: HirType = HirType::Managed(ManagedType::String);

/// The writer that quotes a string: `"` + its units, escaped + `"`.
const QUOTE: &str = "String#json";

/// A writer some call names, and whether it takes the walk's state
/// ([`plan`]'s two modes).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Named {
    name: String,
    walks: bool,
}

/// How a value that is there is written.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Value {
    /// Its shortest digits, or `null` where it is not finite.
    Number,
    /// `true` or `false`.
    Bool,
    /// Quoted, by [`QUOTE`].
    String,
    /// `{}`: a builtin whose instances have no own enumerable property.
    Empty,
    /// Not written: `JSON.stringify` throws a `TypeError`.
    BigInt,
    /// By the dispatcher for its static type, which takes it erased and calls
    /// the writer of whichever owner its layout is.
    Object { dispatcher: Named },
    /// By its array writer.
    Array { writer: Named },
    /// By its table writer: a `Record`, whose keys are what it holds.
    Table { writer: Named },
    /// By the writer of erased values ([`walk`]), which asks its tag what it
    /// is. `absent` says what a null pointer means where it is not yet erased.
    Any { absent: Absent },
}

/// How a value is held, which says what its absences are: what decides
/// whether it is written as itself, as `null`, or -- in an object -- not at all.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Held {
    /// As itself, never absent.
    Present,
    /// A reference whose null pointer is `null`, written `null`.
    OrNull,
    /// A reference whose null pointer is `undefined`: omitted from an object,
    /// `null` in an array.
    OrUndefined,
    /// A reference of a type a generic computes, `T[K]` or a conditional: which
    /// absence a null pointer is depends on the type arguments, and this copy's
    /// are not worked through it. Stops by name where it is null.
    OrEither,
    /// Erased, as an optional property is: the tag `undefined` is as
    /// [`Held::OrUndefined`]'s null, `null` (where the type admits it) is
    /// written `null`, and any other is the value, unerased to `have`.
    Erased { have: HirType, nullable: bool },
}

/// How one value is written: what it is, and how it is held.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Plan {
    value: Value,
    held: Held,
}

impl Plan {
    const fn present(value: Value) -> Self {
        Self {
            value,
            held: Held::Present,
        }
    }

    /// Whether the value may be one an object omits: `undefined`, or a
    /// function or a symbol where only its tag says what it is.
    const fn omittable(&self) -> bool {
        matches!(self.held, Held::OrUndefined | Held::Erased { .. })
            || matches!(self.value, Value::Any { .. })
    }

    /// Whether writing it takes the walk's state.
    const fn walks(&self) -> bool {
        match &self.value {
            Value::Number | Value::Bool | Value::String | Value::Empty => false,
            Value::BigInt | Value::Any { .. } => true,
            Value::Object { dispatcher: named }
            | Value::Array { writer: named }
            | Value::Table { writer: named } => named.walks,
        }
    }

    /// Whether what it writes can hold the container it is in.
    const fn nests(&self) -> bool {
        self.walks() && !matches!(self.value, Value::BigInt)
    }

    /// A spelling unique to the value's writing, which names an array writer
    /// by its element.
    fn key(&self) -> String {
        let name = match &self.value {
            Value::Number => "number",
            Value::Bool => "boolean",
            Value::String => "string",
            Value::Empty => "{}",
            Value::BigInt => "bigint",
            Value::Any { .. } => "any",
            Value::Object { dispatcher: named }
            | Value::Array { writer: named }
            | Value::Table { writer: named } => named.name.as_str(),
        };
        match &self.held {
            Held::Present => name.to_owned(),
            Held::OrNull => format!("{name} | null"),
            Held::OrUndefined => format!("{name} | undefined"),
            Held::OrEither => format!("{name} | null?"),
            Held::Erased { nullable: true, .. } => format!("{name} | null | undefined?"),
            Held::Erased {
                nullable: false, ..
            } => format!("{name} | undefined?"),
        }
    }
}

/// Whether an `undefined` value can still reach a write: an array's element,
/// which writes it `null`, or a member, which tested it and omitted it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Undefined {
    WritesNull,
    Tested,
}

/// Whether a member has been written yet, where the writer knows.
#[derive(Debug, Clone, Copy)]
enum Wrote {
    No,
    Yes,
    /// Decided at run time, by an omittable member before: this `Bool`.
    Flag(ValueId),
}

/// What every operation of one writer shares.
#[derive(Debug, Clone)]
struct Cx {
    origin: Origin,
    /// The walk's state ([`walk`]), where the writer takes it.
    walk: Option<ValueId>,
    indent: Option<Indent>,
}

/// A writer some call names: the function, and what it writes.
#[derive(Debug, Clone)]
pub(super) struct Writer {
    pub name: String,
    shape: Shape,
    /// The call whose planning asked, for the origin the function carries.
    site: NodeId,
    specialization: Option<Specialization>,
}

#[derive(Debug, Clone)]
enum Shape {
    /// `{` each member `}`, of an object laid out as owner `ty`; `[` each
    /// element `]` of a tuple.
    Object {
        ty: TypeId,
        members: Vec<Member>,
        tuple: bool,
        /// Its constructor's name, which a cycle's message says.
        constructor: String,
        walks: bool,
    },
    /// An erased object of a static type: its layout tested against each
    /// owner that reaches the type, and that owner's writer called.
    Dispatch {
        owners: Vec<(TypeId, Named)>,
        walks: bool,
    },
    /// `[` each element `,`-separated `]`, of an array whose slots are `have`.
    Array { element: Plan, have: HirType },
    /// `{` each entry `}`, of a table, each value read back erased.
    Table { element: Plan },
    /// A string, quoted.
    Quote,
    /// One of the functions of a walk.
    Walk(walk::Part),
}

/// The array writers that read tagged slots. Each writer's parameter belongs
/// to the storage class of the arrays it reads, including arrays it receives
/// from another writer.
#[derive(Default)]
pub(super) struct ArrayWriters(rustc_hash::FxHashSet<String>);

impl ArrayWriters {
    fn is_tagged(&self, name: &str) -> bool {
        self.0.contains(name)
    }

    /// Read the settled slots from the writer signature. A newly tagged
    /// writer needs a walk, so plan it again together with the calls that
    /// thread its state and handle its error. A new erased object arm may
    /// name another array writer.
    pub(super) fn observe(&mut self, lowered: &Lowered) -> bool {
        let narrow = &lowered.arrivals.json_narrow_array_writers;
        if narrow.is_empty() {
            return false;
        }
        let before = self.0.len();
        for func in &lowered.program.funcs {
            if let Some(base) = narrow.get(&func.name)
                && matches!(
                    func.params.get(1).map(|param| &param.ty),
                    Some(HirType::Managed(ManagedType::Array(slot))) if **slot == HirType::Erased
                )
            {
                self.0.insert(base.as_ref().unwrap_or(&func.name).clone());
            }
        }
        self.0.len() != before
    }
}

/// One member an object writer writes.
#[derive(Debug, Clone)]
struct Member {
    /// `"name":`, quoted here once; empty in a tuple.
    key: String,
    /// The name itself, which a cycle's message says.
    name: String,
    /// The slot it is read from, and the slot's type.
    field: u32,
    ty: HirType,
    plan: Plan,
}

/// Build every writer the lowered bodies named, once each.
///
/// Planning a call names every writer its type reaches, so building one never
/// names another that is not already here.
pub(super) fn lower_writers(
    layout_collector: &mut LayoutCollector,
    snapshot: &LoweringSnapshot<'_>,
    shared: &Shared,
    lowered: &mut Lowered,
    wanted: &mut std::collections::BTreeSet<usize>,
) {
    let mut made = rustc_hash::FxHashSet::default();
    let mut waiting = std::mem::take(&mut lowered.arrivals.json_writers);
    // The writer of erased objects has an arm per layout an erased value may
    // have, which is known once every other writer is made: a writer erases
    // too. An arm's own writers can erase more, so it is planned again until
    // what it covers holds still.
    let mut any_object: Option<(NodeId, Vec<TypeId>, Vec<walk::Arm>)> = None;
    loop {
        while let Some(writer) = waiting.pop() {
            if !made.insert(writer.name.clone()) {
                continue;
            }
            if writer.name == walk::ANY_OBJECT {
                any_object = Some((writer.site, Vec::new(), Vec::new()));
                continue;
            }
            build_writer(layout_collector, snapshot, shared, lowered, wanted, &writer);
            waiting.append(&mut lowered.arrivals.json_writers);
        }
        let Some((site, covered, arms)) = &mut any_object else {
            return;
        };
        let mut builder = writer_builder(snapshot, shared);
        let owners = walk::erasable(&builder, lowered);
        if owners == *covered {
            let writer = Writer {
                name: walk::ANY_OBJECT.to_owned(),
                shape: Shape::Walk(walk::Part::AnyObject(std::mem::take(arms))),
                site: *site,
                specialization: None,
            };
            build_writer(layout_collector, snapshot, shared, lowered, wanted, &writer);
            return;
        }
        *arms = builder.json_arms(*site, &owners);
        *covered = owners;
        builder.harvest(wanted, &mut lowered.arrivals);
        layout_collector.collect(&mut lowered.program, builder.layouts.into_layouts());
        waiting.append(&mut lowered.arrivals.json_writers);
    }
}

fn writer_builder<'a>(snapshot: &'a LoweringSnapshot<'a>, shared: &'a Shared) -> FuncBuilder<'a> {
    shared.builder(
        snapshot,
        NO_FOREIGN.get_or_init(rustc_hash::FxHashMap::default),
        super::Copy::default(),
    )
}

fn build_writer(
    layout_collector: &mut LayoutCollector,
    snapshot: &LoweringSnapshot<'_>,
    shared: &Shared,
    lowered: &mut Lowered,
    wanted: &mut std::collections::BTreeSet<usize>,
    writer: &Writer,
) {
    let mut builder = writer_builder(snapshot, shared);
    let func = builder.lower_json_writer(writer);
    if let Shape::Array { have, .. } = &writer.shape
        && crate::hir::widened_arrays::viewable(have, &HirType::Erased)
    {
        let base = writer.specialization.as_ref().map(|copy| copy.base.clone());
        lowered
            .arrivals
            .json_narrow_array_writers
            .insert(writer.name.clone(), base);
    }
    lowered.program.funcs.push(func);
    builder.harvest(wanted, &mut lowered.arrivals);
    layout_collector.collect(&mut lowered.program, builder.layouts.into_layouts());
}

/// `name` as a JSON string: `QuoteJSONString` over a Rust string, which has no
/// unpaired surrogate to escape.
fn quoted(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 2);
    out.push('"');
    for c in name.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{c}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            c if u32::from(c) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// What each ASCII unit is escaped as, by its code: `0` where it is written as
/// itself, `u` where it is `\u00XX`, else the letter after the backslash.
fn ascii_escapes() -> String {
    (0u8..128)
        .map(|unit| match unit {
            0x08 => 'b',
            0x09 => 't',
            0x0a => 'n',
            0x0c => 'f',
            0x0d => 'r',
            0x22 => '"',
            0x5c => '\\',
            unit if unit < 0x20 => 'u',
            _ => '0',
        })
        .collect()
}

/// The writer that quotes a string, as a call names it.
fn quoting() -> Named {
    Named {
        name: QUOTE.to_owned(),
        walks: false,
    }
}

/// Whether two owners' writers write alike: the same keys, slots and plans.
fn same_members(a: &[Member], b: &[Member]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(a, b)| a.key == b.key && a.field == b.field && a.plan == b.plan)
}

/// A writer's parameter.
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

impl FuncBuilder<'_> {
    /// Whether `callee` is `JSON.stringify` of the global the language's own
    /// library declares; a `JSON` the program declares is its own.
    pub(super) fn is_json_stringify(&self, callee: NodeId) -> bool {
        self.builtin_global_member(callee)
            .is_some_and(|(global, member)| global.name == "JSON" && member == "stringify")
    }

    pub(super) fn lower_json_call(
        &mut self,
        id: NodeId,
        callee: NodeId,
        arguments: &[NodeId],
    ) -> Option<Result<ValueId, Diagnostic>> {
        if self.is_json_stringify(callee) {
            Some(self.lower_json_stringify(id, arguments))
        } else if self.is_json_parse(callee) {
            Some(match super::json_parse::typed_parse(self, id) {
                Some(target) => self.lower_typed_json_parse(id, arguments, target),
                None => self.lower_untyped_json_parse(id, arguments),
            })
        } else {
            None
        }
    }

    /// `JSON.stringify(value)`: the value's writer, appending onto `""`, and
    /// the text opened up where the call gives an indent.
    pub(super) fn lower_json_stringify(
        &mut self,
        id: NodeId,
        arguments: &[NodeId],
    ) -> Result<ValueId, Diagnostic> {
        let (argument, replacer, space) = match arguments {
            [argument] => (argument, None, None),
            [argument, replacer] => (argument, Some(*replacer), None),
            [argument, replacer, space] => (argument, Some(*replacer), Some(*space)),
            _ => {
                return Err(
                    self.unsupported(id, "`JSON.stringify` of other than one to three arguments")
                );
            }
        };
        if replacer.is_some_and(|replacer| !self.is_a_written_absence(replacer)) {
            return Err(self.unsupported(id, "`JSON.stringify` with a replacer"));
        }
        let value = if self.answered_type(*argument) == Some(HirType::Erased) {
            self.lower_preserving_absence(*argument, &HirType::Erased)?
        } else {
            self.lower_expression(*argument)?
        };
        let mut gap = match space {
            Some(space) => self.json_gap(space)?,
            None => Gap::Compact,
        };
        let have = self.values[value.0 as usize].ty.clone();
        let plan = match self.snapshot.node_types.get(argument).copied() {
            Some(ty) => self.json_plan(id, *argument, &have, ty, &mut gap),
            None => Err("a value the checker gave no type".to_owned()),
        }
        .map_err(|why| self.unsupported(id, &format!("`JSON.stringify` of {why}")))?;
        let origin = self.origin(id);
        let walk = plan.walks().then(|| self.json_walk_state(&origin));
        let cx = Cx {
            origin,
            walk,
            indent: None,
        };
        let value = self.json_settled(value, &plan, &cx);
        if plan.omittable() {
            let what = "`JSON.stringify` of a value that is `undefined`, a function or a symbol, \
                        whose answer is `undefined` where its type says a string";
            let stated = self.snapshot.node_types.get(argument);
            if stated.is_some_and(|&ty| self.json_states_no_text(ty)) {
                return Err(self.unsupported(id, what));
            }
            let missing = self.json_is_omitted(value, &plan, &cx);
            self.json_stops_where(missing, what, &cx);
        }
        let empty = self.push(OpKind::ConstString("".into()), STRING, cx.origin.clone());
        let written = self.json_write_held(empty, value, &plan, Undefined::Tested, &cx);
        // The writers carry a refusal past the string limit to their answer
        // without reading it (`json_concat`), and the call throws here.
        self.guard_refusal(id, written)?;
        self.throw_walk_failure(id, &cx)?;
        self.json_indented(id, written, gap)
    }

    /// Console's %j uses the same typed writer over an already-evaluated
    /// value. It renders a missing JSON result as the word "undefined".
    pub(super) fn json_console_argument(
        &mut self,
        site: NodeId,
        value: ValueId,
        spelled_absence: bool,
    ) -> Result<ValueId, Diagnostic> {
        if spelled_absence {
            return Ok(value);
        }
        let source = self
            .snapshot
            .node_types
            .get(&site)
            .copied()
            .ok_or_else(|| self.unsupported(site, "a %j operand without a checked type"))?;
        let origin = self.origin(site);
        let empty = self.push(OpKind::ConstString("".into()), STRING, origin.clone());
        if self.json_states_no_text(source) {
            return Ok(self.push(OpKind::ConstString("undefined".into()), STRING, origin));
        }
        let have = self.values[value.0 as usize].ty.clone();
        let plan = self
            .json_plan(site, site, &have, source, &mut Gap::Compact)
            .map_err(|why| self.unsupported(site, &format!("a %j operand of {why}")))?;
        let walk = plan.walks().then(|| self.json_walk_state(&origin));
        let cx = Cx {
            origin,
            walk,
            indent: None,
        };
        let value = self.json_settled(value, &plan, &cx);
        let written = if plan.omittable() {
            let omitted = self.json_is_omitted(value, &plan, &cx);
            self.json_either(
                empty,
                omitted,
                &cx,
                |this, out| this.json_text(out, "undefined", &cx),
                |this, out| this.json_write_held(out, value, &plan, Undefined::Tested, &cx),
            )
        } else {
            self.json_write_held(empty, value, &plan, Undefined::Tested, &cx)
        };
        self.guard_refusal(site, written)?;
        self.json_console_walk_failure(site, written, &cx)
    }

    /// Append `value`, which is there, written as `how` says, onto `out`: the
    /// string that follows, in the block the builder is left in.
    fn json_write(&mut self, out: ValueId, value: ValueId, how: &Value, cx: &Cx) -> ValueId {
        match how {
            Value::Number => {
                let value = if matches!(self.values[value.0 as usize].ty, HirType::Int { .. }) {
                    self.push(OpKind::Convert(value), HirType::NUMBER, cx.origin.clone())
                } else {
                    value
                };
                let finite = self.runtime_call(
                    "nts_is_finite",
                    vec![value],
                    HirType::Bool,
                    cx.origin.clone(),
                );
                self.json_either(
                    out,
                    finite,
                    cx,
                    |this, out| {
                        let digits = this.runtime_call(
                            "nts_number_to_string",
                            vec![value],
                            STRING,
                            cx.origin.clone(),
                        );
                        this.json_concat(out, digits, cx)
                    },
                    |this, out| this.json_text(out, "null", cx),
                )
            }
            Value::Bool => self.json_either(
                out,
                value,
                cx,
                |this, out| this.json_text(out, "true", cx),
                |this, out| this.json_text(out, "false", cx),
            ),
            Value::String => self.json_call(&quoting(), out, value, cx),
            Value::Empty => self.json_text(out, "{}", cx),
            Value::BigInt => {
                self.json_fail_text("Do not know how to serialize a BigInt", cx);
                out
            }
            Value::Object { dispatcher } => {
                let erased = self.json_erase(value, Absent::Impossible, cx);
                self.json_call(dispatcher, out, erased, cx)
            }
            Value::Array { writer } | Value::Table { writer } => {
                self.json_call(writer, out, value, cx)
            }
            Value::Any { absent } => {
                let erased = self.json_erase(value, *absent, cx);
                self.json_call(&walk::any(), out, erased, cx)
            }
        }
    }

    /// Append `value`, held as `plan` says, onto `out`: `null` for an
    /// absence it writes, else the value. `undefined` says whether an
    /// `undefined` is still possible here -- an array's element, written
    /// `null` -- or was tested before, by a member that omits it.
    fn json_write_held(
        &mut self,
        out: ValueId,
        value: ValueId,
        plan: &Plan,
        undefined: Undefined,
        cx: &Cx,
    ) -> ValueId {
        let null_writes = |this: &mut Self, out: ValueId| this.json_text(out, "null", cx);
        match &plan.held {
            Held::Present => self.json_write(out, value, &plan.value, cx),
            Held::OrUndefined if undefined == Undefined::Tested => {
                self.json_write(out, value, &plan.value, cx)
            }
            Held::OrNull | Held::OrUndefined => {
                let absent = self.json_is_null(value, cx);
                self.json_either(out, absent, cx, null_writes, |this, out| {
                    this.json_write(out, value, &plan.value, cx)
                })
            }
            Held::OrEither => {
                let absent = self.json_is_null(value, cx);
                self.json_stops_where(absent, "`JSON.stringify` of a value of a type a generic computes, that is `null` or `undefined`, which one null pointer cannot tell apart", cx);
                self.json_write(out, value, &plan.value, cx)
            }
            Held::Erased { have, nullable } => {
                let present = |this: &mut Self, out: ValueId| {
                    // An object's dispatcher takes it erased, as it is held.
                    let read = if matches!(plan.value, Value::Object { .. }) {
                        value
                    } else {
                        this.push(OpKind::unerase(value), have.clone(), cx.origin.clone())
                    };
                    this.json_write(out, read, &plan.value, cx)
                };
                let unwritten = |this: &mut Self, out: ValueId| {
                    if *nullable {
                        let null = this.json_has_tag(value, tags::NULL, cx);
                        this.json_either(out, null, cx, null_writes, present)
                    } else {
                        present(this, out)
                    }
                };
                if undefined == Undefined::Tested {
                    unwritten(self, out)
                } else {
                    let missing = self.json_has_tag(value, tags::UNDEFINED, cx);
                    self.json_either(out, missing, cx, null_writes, unwritten)
                }
            }
        }
    }

    /// One member: its key and value, after a `,` where one was written
    /// before; nothing at all where it is omittable and `undefined`. `pending`
    /// is constant text not yet appended, so a key joins the punctuation
    /// before it.
    fn json_member(
        &mut self,
        out: ValueId,
        pending: &mut String,
        wrote: Wrote,
        object: ValueId,
        member: &Member,
        cx: &Cx,
    ) -> (ValueId, Wrote) {
        let field = self.push(
            OpKind::FieldGet {
                object,
                field: member.field,
            },
            member.ty.clone(),
            cx.origin.clone(),
        );
        let field = self.json_settled(field, &member.plan, cx);
        let keyed = |this: &mut Self, out: ValueId, pending: &mut String, wrote: Wrote| {
            let out = this.json_key(out, pending, wrote, &member.key, cx);
            if member.plan.nests() {
                this.json_at_key(&member.name, cx);
            }
            this.json_write_held(out, field, &member.plan, Undefined::Tested, cx)
        };
        if !member.plan.omittable() {
            let out = keyed(self, out, pending, wrote);
            return (out, Wrote::Yes);
        }
        let out = self.json_flush(out, pending, cx);
        let missing = self.json_is_omitted(field, &member.plan, cx);
        let (written, omitted, join) = (self.new_block(), self.new_block(), self.new_block());
        let joined = self.push_block_param(join, STRING, cx.origin.clone());
        let flag = (!matches!(wrote, Wrote::Yes))
            .then(|| self.push_block_param(join, HirType::Bool, cx.origin.clone()));
        self.json_branch(missing, (omitted, Vec::new()), (written, Vec::new()));
        self.switch_to(written);
        let out_written = keyed(self, out, &mut String::new(), wrote);
        let mut args = vec![out_written];
        if flag.is_some() {
            args.push(self.push(OpKind::ConstBool(true), HirType::Bool, cx.origin.clone()));
        }
        self.json_jump(join, args);
        self.switch_to(omitted);
        let mut args = vec![out];
        match wrote {
            Wrote::Yes => {}
            Wrote::No => {
                args.push(self.push(OpKind::ConstBool(false), HirType::Bool, cx.origin.clone()));
            }
            Wrote::Flag(flag) => args.push(flag),
        }
        self.json_jump(join, args);
        self.switch_to(join);
        (joined, flag.map_or(Wrote::Yes, Wrote::Flag))
    }

    /// Append the next key, joining it to the static punctuation and gap.
    fn json_key(
        &mut self,
        out: ValueId,
        pending: &mut String,
        wrote: Wrote,
        key: &str,
        cx: &Cx,
    ) -> ValueId {
        let mut spaced = String::new();
        let suffix = if let Some(indent) = cx.indent {
            indent.item(&mut spaced);
            if !key.is_empty() {
                spaced.push_str(key);
                spaced.push(' ');
            }
            spaced.as_str()
        } else {
            key
        };
        let out = match wrote {
            Wrote::No => out,
            Wrote::Yes => {
                pending.push(',');
                out
            }
            Wrote::Flag(flag) => {
                let out = self.json_flush(out, pending, cx);
                if cx.indent.is_some() {
                    return self.json_either(
                        out,
                        flag,
                        cx,
                        |this, out| this.json_text(out, &format!(",{suffix}"), cx),
                        |this, out| this.json_text(out, suffix, cx),
                    );
                }
                self.json_either(
                    out,
                    flag,
                    cx,
                    |this, out| this.json_text(out, ",", cx),
                    |_, out| out,
                )
            }
        };
        pending.push_str(suffix);
        self.json_flush(out, pending, cx)
    }

    /// Only a container that wrote at least one entry has a closing line.
    fn json_close(
        &mut self,
        out: ValueId,
        pending: &mut String,
        wrote: Wrote,
        bracket: char,
        cx: &Cx,
    ) -> ValueId {
        if let Some(indent) = cx.indent {
            match wrote {
                Wrote::No => {}
                Wrote::Yes => indent.close(pending),
                Wrote::Flag(flag) => {
                    let out = self.json_flush(out, pending, cx);
                    return self.json_either(
                        out,
                        flag,
                        cx,
                        |this, out| {
                            this.json_close(out, &mut String::new(), Wrote::Yes, bracket, cx)
                        },
                        |this, out| {
                            this.json_close(out, &mut String::new(), Wrote::No, bracket, cx)
                        },
                    );
                }
            }
        }
        pending.push(bracket);
        self.json_flush(out, pending, cx)
    }

    /// `value`, held as `plan` says, in the form its tests and its writer
    /// read: one whose kind only its tag says is erased first.
    fn json_settled(&mut self, value: ValueId, plan: &Plan, cx: &Cx) -> ValueId {
        match &plan.value {
            Value::Any { absent } => self.json_erase(value, *absent, cx),
            _ => value,
        }
    }

    /// Whether `value`, settled as `plan` says, is one an object omits.
    fn json_is_omitted(&mut self, value: ValueId, plan: &Plan, cx: &Cx) -> ValueId {
        if matches!(plan.value, Value::Any { .. }) {
            let undefined = self.json_has_tag(value, tags::UNDEFINED, cx);
            let function = self.json_has_tag(value, tags::FUNCTION, cx);
            let symbol = self.json_has_tag(value, tags::SYMBOL, cx);
            let either = self.bool_join(undefined, function, true, &cx.origin);
            return self.bool_join(either, symbol, true, &cx.origin);
        }
        match &plan.held {
            Held::Erased { .. } => self.json_has_tag(value, tags::UNDEFINED, cx),
            _ => self.json_is_null(value, cx),
        }
    }

    /// `value` erased, a null pointer as `absent`; itself where it already is.
    fn json_erase(&mut self, value: ValueId, absent: Absent, cx: &Cx) -> ValueId {
        if self.values[value.0 as usize].ty == HirType::Erased {
            return value;
        }
        self.push(
            OpKind::Erase {
                value,
                absent,
                slots: Absent::Impossible,
            },
            HirType::Erased,
            cx.origin.clone(),
        )
    }

    /// `out` with the pending constant text appended, which is then empty.
    fn json_flush(&mut self, out: ValueId, pending: &mut String, cx: &Cx) -> ValueId {
        if pending.is_empty() {
            return out;
        }
        let text = std::mem::take(pending);
        self.json_text(out, &text, cx)
    }

    /// Whether a reference is its null pointer.
    fn json_is_null(&mut self, value: ValueId, cx: &Cx) -> ValueId {
        let ty = self.values[value.0 as usize].ty.clone();
        let null = self.push(OpKind::ConstNull, ty, cx.origin.clone());
        self.push(
            OpKind::Binary {
                op: BinOp::Eq,
                lhs: value,
                rhs: null,
            },
            HirType::Bool,
            cx.origin.clone(),
        )
    }

    /// Whether an erased value carries `tag`.
    fn json_has_tag(&mut self, value: ValueId, tag: u32, cx: &Cx) -> ValueId {
        let unsigned = HirType::Int {
            bits: 32,
            signed: false,
        };
        let held = self.push(OpKind::TagOf { value }, unsigned.clone(), cx.origin.clone());
        let wanted = self.push(
            OpKind::ConstInt(i128::from(tag)),
            unsigned,
            cx.origin.clone(),
        );
        self.push(
            OpKind::Binary {
                op: BinOp::Eq,
                lhs: held,
                rhs: wanted,
            },
            HirType::Bool,
            cx.origin.clone(),
        )
    }

    /// `cond ? then(out) : otherwise(out)`, joined: the string either wrote.
    fn json_either(
        &mut self,
        out: ValueId,
        cond: ValueId,
        cx: &Cx,
        then: impl FnOnce(&mut Self, ValueId) -> ValueId,
        otherwise: impl FnOnce(&mut Self, ValueId) -> ValueId,
    ) -> ValueId {
        let (yes, no, join) = (self.new_block(), self.new_block(), self.new_block());
        let joined = self.push_block_param(join, STRING, cx.origin.clone());
        self.json_branch(cond, (yes, Vec::new()), (no, Vec::new()));
        self.switch_to(yes);
        let written = then(self, out);
        self.json_jump(join, vec![written]);
        self.switch_to(no);
        let written = otherwise(self, out);
        self.json_jump(join, vec![written]);
        self.switch_to(join);
        joined
    }

    fn json_branch(
        &mut self,
        cond: ValueId,
        (then_target, then_args): (super::BlockId, Vec<ValueId>),
        (else_target, else_args): (super::BlockId, Vec<ValueId>),
    ) {
        self.terminate(Terminator::Branch {
            cond,
            then_target,
            then_args,
            else_target,
            else_args,
        });
    }

    fn json_jump(&mut self, target: super::BlockId, args: Vec<ValueId>) {
        self.terminate(Terminator::Jump { target, args });
    }

    fn json_call(&mut self, writer: &Named, out: ValueId, value: ValueId, cx: &Cx) -> ValueId {
        let mut args = vec![out, value];
        if writer.walks {
            args.extend(cx.walk);
        }
        self.push(
            OpKind::Call {
                callee: Callee::Direct(writer.name.clone()),
                args,
                frame: None,
            },
            STRING,
            cx.origin.clone(),
        )
    }

    /// `lhs + rhs` in a writer, untested: a writer's string goes only into
    /// another concatenation, a writer's `out` or its answer, each of which
    /// carries a refusal past the limit on ([`crate::hir::string_limit`]), so
    /// `JSON.stringify` tests the one string it answers.
    fn json_concat(&mut self, lhs: ValueId, rhs: ValueId, cx: &Cx) -> ValueId {
        self.push(
            OpKind::Binary {
                op: BinOp::Concat,
                lhs,
                rhs,
            },
            STRING,
            cx.origin.clone(),
        )
    }

    fn json_text(&mut self, out: ValueId, text: &str, cx: &Cx) -> ValueId {
        let text = self.push(
            OpKind::ConstString(text.to_owned().into()),
            STRING,
            cx.origin.clone(),
        );
        self.json_concat(out, text, cx)
    }

    fn json_binary(&mut self, op: BinOp, lhs: ValueId, rhs: ValueId, cx: &Cx) -> ValueId {
        self.push(
            OpKind::Binary { op, lhs, rhs },
            HirType::Bool,
            cx.origin.clone(),
        )
    }

    fn json_number(&mut self, value: f64, cx: &Cx) -> ValueId {
        self.push(
            OpKind::ConstFloat(value),
            HirType::NUMBER,
            cx.origin.clone(),
        )
    }

    fn json_compare(&mut self, op: BinOp, lhs: ValueId, rhs: f64, cx: &Cx) -> ValueId {
        let rhs = self.json_number(rhs, cx);
        self.push(
            OpKind::Binary { op, lhs, rhs },
            HirType::Bool,
            cx.origin.clone(),
        )
    }

    fn json_add(&mut self, lhs: ValueId, rhs: f64, cx: &Cx) -> ValueId {
        let rhs = self.json_number(rhs, cx);
        self.push(
            OpKind::Binary {
                op: BinOp::Add,
                lhs,
                rhs,
            },
            HirType::NUMBER,
            cx.origin.clone(),
        )
    }

    fn json_unit(&mut self, string: ValueId, index: ValueId, cx: &Cx) -> ValueId {
        self.push(
            OpKind::StringUnitAt {
                string,
                index,
                checked: true,
            },
            HirType::NUMBER,
            cx.origin.clone(),
        )
    }

    /// One writer's function: `(out, value) => out`, with `value` written.
    fn lower_json_writer(&mut self, writer: &Writer) -> super::Func {
        let origin = self.origin(writer.site);
        if let Shape::Walk(part) = &writer.shape {
            return self.lower_json_walk(&writer.name, part, &origin);
        }
        let (value_ty, walks) = match &writer.shape {
            Shape::Object { ty, walks, .. } => (HirType::Managed(ManagedType::Object(*ty)), *walks),
            Shape::Array { element, have } => (
                HirType::Managed(ManagedType::Array(Box::new(have.clone()))),
                element.walks(),
            ),
            Shape::Table { element } => (walk::table(), element.walks()),
            Shape::Dispatch { walks, .. } => (HirType::Erased, *walks),
            Shape::Quote | Shape::Walk(_) => (STRING, false),
        };
        let mut params = vec![
            Param {
                shape: ParamShape::TextDestination,
                ..json_param("out", &STRING, &origin)
            },
            json_param("value", &value_ty, &origin),
        ];
        let out = self.push(OpKind::Param(0), STRING, origin.clone());
        let value = self.push(OpKind::Param(1), value_ty, origin.clone());
        let walk = walks.then(|| {
            params.push(json_param("walk", &walk::state_type(), &origin));
            self.push(OpKind::Param(2), walk::state_type(), origin.clone())
        });
        let cx = Cx {
            origin,
            walk,
            indent: writer.specialization.as_ref().map(|copy| copy.indent),
        };
        let written = match &writer.shape {
            Shape::Object {
                members,
                tuple,
                constructor,
                ..
            } => self.json_entered(out, value, constructor, &cx, |this, out| {
                if *tuple {
                    this.json_tuple_body(out, value, members, &cx)
                } else {
                    this.json_observed_body(writer.site, out, value, members, &cx)
                }
            }),
            Shape::Array { element, have } => {
                self.json_entered(out, value, "Array", &cx, |this, out| {
                    let length =
                        this.push(OpKind::Length(value), HirType::NUMBER, cx.origin.clone());
                    this.json_elements(out, length, element, &cx, |this, index| {
                        this.push(
                            OpKind::ArrayGet {
                                array: value,
                                index,
                                checked: true,
                            },
                            have.clone(),
                            cx.origin.clone(),
                        )
                    })
                })
            }
            Shape::Table { element } => {
                self.json_entered(out, value, "Object", &cx, |this, out| {
                    this.json_table_body(out, value, element, &cx)
                })
            }
            Shape::Dispatch { owners, .. } => self.json_dispatch_body(out, value, owners, &cx),
            Shape::Quote | Shape::Walk(_) => self.json_quote_body(out, value, &cx),
        };
        self.terminate(Terminator::Return(Some(written)));
        self.finish(writer.name.clone(), params, STRING, cx.origin, false)
    }

    fn json_observed_body(
        &mut self,
        site: NodeId,
        out: ValueId,
        object: ValueId,
        members: &[Member],
        cx: &Cx,
    ) -> ValueId {
        let cases = self.json_record_cases(site, object, site);
        self.over_json_records(
            object,
            cases,
            &STRING,
            &cx.origin,
            |this, record, object, owner, layout| {
                Ok(
                    this.json_keyed_body(out, record, &walk::any_plan(), cx, |this, key, _| {
                        this.json_record_value((object, owner, layout), record, key, &cx.origin)
                    }),
                )
            },
            |this| Ok(this.json_object_body(out, object, members, cx)),
        )
        .expect("writing a planned object is infallible")
    }

    fn json_object_body(
        &mut self,
        out: ValueId,
        object: ValueId,
        members: &[Member],
        cx: &Cx,
    ) -> ValueId {
        let mut pending = String::from("{");
        let (mut out, mut wrote) = (out, Wrote::No);
        for member in members {
            (out, wrote) = self.json_member(out, &mut pending, wrote, object, member, cx);
        }
        self.json_close(out, &mut pending, wrote, '}', cx)
    }

    /// `[`, each position's element, `]`: a tuple, whose length its type fixes.
    fn json_tuple_body(
        &mut self,
        out: ValueId,
        tuple: ValueId,
        members: &[Member],
        cx: &Cx,
    ) -> ValueId {
        let mut out = out;
        let mut pending = String::from("[");
        for (index, member) in members.iter().enumerate() {
            let wrote = if index == 0 { Wrote::No } else { Wrote::Yes };
            out = self.json_key(out, &mut pending, wrote, "", cx);
            let field = self.push(
                OpKind::FieldGet {
                    object: tuple,
                    field: member.field,
                },
                member.ty.clone(),
                cx.origin.clone(),
            );
            if member.plan.nests() {
                let index = self.json_number(f64::from(member.field), cx);
                let index = self.json_erase(index, Absent::Impossible, cx);
                self.json_at(index, cx);
            }
            out = self.json_write_held(out, field, &member.plan, Undefined::WritesNull, cx);
        }
        let wrote = if members.is_empty() {
            Wrote::No
        } else {
            Wrote::Yes
        };
        self.json_close(out, &mut pending, wrote, ']', cx)
    }

    /// The writer of whichever owner's layout the object has; none matching
    /// stops by name.
    fn json_dispatch_body(
        &mut self,
        out: ValueId,
        erased: ValueId,
        owners: &[(TypeId, Named)],
        cx: &Cx,
    ) -> ValueId {
        let end = self.new_block();
        let ended = self.push_block_param(end, STRING, cx.origin.clone());
        let arms: Vec<walk::Arm> = owners
            .iter()
            .map(|(owner, writer)| (*owner, Ok(writer.clone())))
            .collect();
        self.json_layout_tests(out, erased, &arms, end, cx);
        self.json_stop(
            "`JSON.stringify` of an object whose layout none of its type's writers is for",
            cx,
        );
        self.switch_to(end);
        ended
    }

    /// `[`, each of `length` elements with a `,` before all but the first,
    /// `]`: `read` answers the one at an index.
    fn json_elements(
        &mut self,
        out: ValueId,
        length: ValueId,
        element: &Plan,
        cx: &Cx,
        read: impl FnOnce(&mut Self, ValueId) -> ValueId,
    ) -> ValueId {
        if cx.indent.is_none() {
            return self.json_items(out, length, element, cx, read);
        }
        let nonempty = self.json_compare(BinOp::Gt, length, 0.0, cx);
        self.json_either(
            out,
            nonempty,
            cx,
            |this, out| this.json_items(out, length, element, cx, read),
            |this, out| this.json_text(out, "[]", cx),
        )
    }

    /// An indented nonempty array enters at its first item, with the opening
    /// bracket and line break fused. Subsequent trips use the comma prefix.
    fn json_items(
        &mut self,
        out: ValueId,
        length: ValueId,
        element: &Plan,
        cx: &Cx,
        read: impl FnOnce(&mut Self, ValueId) -> ValueId,
    ) -> ValueId {
        let mut opening = String::from("[");
        let mut separator = String::from(",");
        if let Some(indent) = cx.indent {
            indent.item(&mut opening);
            indent.item(&mut separator);
        }
        let opened = self.json_text(out, &opening, cx);
        let zero = self.json_number(0.0, cx);
        let head = self.new_block();
        let body = cx.indent.is_none().then(|| self.new_block());
        let (comma, item, done) = (self.new_block(), self.new_block(), self.new_block());
        let string_and_index = |this: &mut Self, block| {
            (
                this.push_block_param(block, STRING, cx.origin.clone()),
                this.push_block_param(block, HirType::NUMBER, cx.origin.clone()),
            )
        };
        let (head_out, head_at) = string_and_index(self, head);
        let body = body.map(|block| (block, string_and_index(self, block)));
        let (comma_out, comma_at) = string_and_index(self, comma);
        let (item_out, item_at) = string_and_index(self, item);
        let done_out = self.push_block_param(done, STRING, cx.origin.clone());
        let first = if body.is_some() { head } else { item };
        self.json_jump(first, vec![opened, zero]);

        self.switch_to(head);
        let more = self.json_binary(BinOp::Lt, head_at, length, cx);
        self.json_branch(
            more,
            (
                body.map_or(comma, |(block, _)| block),
                vec![head_out, head_at],
            ),
            (done, vec![head_out]),
        );

        if let Some((body, (body_out, body_at))) = body {
            self.switch_to(body);
            let first = self.json_compare(BinOp::Eq, body_at, 0.0, cx);
            self.json_branch(
                first,
                (item, vec![body_out, body_at]),
                (comma, vec![body_out, body_at]),
            );
        }

        self.switch_to(comma);
        let separated = self.json_text(comma_out, &separator, cx);
        self.json_jump(item, vec![separated, comma_at]);

        self.switch_to(item);
        let slot = read(self, item_at);
        if element.nests() {
            let index = self.json_erase(item_at, Absent::Impossible, cx);
            self.json_at(index, cx);
        }
        let written = self.json_write_held(item_out, slot, element, Undefined::WritesNull, cx);
        let next = self.json_add(item_at, 1.0, cx);
        self.json_jump(head, vec![written, next]);

        self.switch_to(done);
        self.json_close(done_out, &mut String::new(), Wrote::Yes, ']', cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_quoted_as_json_quotes_it() {
        assert_eq!(quoted("id"), "\"id\"");
        assert_eq!(quoted("a\"b\\c"), "\"a\\\"b\\\\c\"");
        assert_eq!(quoted("\n\u{1}é"), "\"\\n\\u0001é\"");
    }

    #[test]
    fn the_ascii_table_marks_what_needs_an_escape() {
        let table: Vec<char> = ascii_escapes().chars().collect();
        assert_eq!(table.len(), 128);
        assert_eq!(table[0x0a], 'n');
        assert_eq!(table[0x01], 'u');
        assert_eq!(table[0x0b], 'u');
        assert_eq!(table[usize::from(b'"')], '"');
        assert_eq!(table[usize::from(b'\\')], '\\');
        assert_eq!(table[usize::from(b'a')], '0');
        assert_eq!(table[0x7f], '0');
    }
}
