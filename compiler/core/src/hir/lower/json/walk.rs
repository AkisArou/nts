//! `JSON.stringify` of a value whose parts are known only while it is
//! written: an erased value (`unknown`, `any`, a union of several kinds), and
//! anything of a recursive type.
//!
//! An erased value's tag says what it is, and an object's layout says which
//! object it is, so [`ANY`] asks the tag and [`ANY_OBJECT`] the layout, and
//! each calls the writer the typed path generates for it: one writer per
//! layout, however its object is reached. The layouts are the ones the
//! program makes and may erase ([`erasable`]), found once every body is
//! lowered.
//!
//! **The state** is one array of erased values, made by the call and handed to
//! every writer that needs it. Its first slot is the message of the first
//! `TypeError` met, or `undefined`; writers never throw, and once it is set no
//! container is entered, so the call throws it as soon as they return. After
//! it, each open container has three: itself, its constructor's name, and the
//! key being written, which is all a cycle's message says. A container is
//! compared with the open ones as it is entered, as V8 does.

use super::{
    Cx, Held, HirType, Lowered, ManagedType, Named, Plan, STRING, Shape, Undefined, Value, Wrote,
    json_param,
};
use crate::hir::lower::{
    Absent, BinOp, BlockId, Callee, Diagnostic, FuncBuilder, NodeId, OpKind, Origin, Terminator,
    TypeId, ValueId,
};
use crate::hir::{ArrayFill, SYNTHETIC_TYPE_FLOOR, claims, made_class, tags};
use nts_semantic_schema::TypeKind;
use std::collections::BTreeSet;

/// The writer of an erased value, by its tag.
const ANY: &str = "JSON#any";
/// The writer of an erased object, by its layout.
pub(super) const ANY_OBJECT: &str = "JSON#anyObject";
/// The writer of an erased array, whatever its elements are.
const ANY_ARRAY: &str = "JSON#anyArray";
/// The writer of an erased table.
const ANY_TABLE: &str = "JSON#anyTable";
/// Open a container: whether it was entered, rather than closing a cycle.
const ENTER: &str = "JSON#enter";
/// Leave the message of the cycle that starts at an open container.
const CIRCULAR: &str = "JSON#circular";

/// How many slots of the state an open container has.
const LEVEL: f64 = 3.0;

/// How many containers after a cycle's first its message names before it
/// elides the rest but the last (V8's `kCircularErrorMessagePrefixCount`).
const NAMED_BEFORE: f64 = 2.0;

/// One function of a walk.
#[derive(Debug, Clone)]
pub(super) enum Part {
    Any,
    /// Each layout an erased object may have, and its writer or why it has
    /// none. Empty until every body is lowered ([`arms`]).
    AnyObject(Vec<Arm>),
    AnyArray,
    Enter,
    Circular,
}

/// One layout of [`Part::AnyObject`].
pub(super) type Arm = (TypeId, Result<Named, String>);

/// The state's type.
pub(super) fn state_type() -> HirType {
    HirType::Managed(ManagedType::Array(Box::new(HirType::Erased)))
}

/// A table as a writer reads it: by string keys, each value erased.
pub(super) fn table() -> HirType {
    HirType::Managed(ManagedType::Table(
        Box::new(STRING),
        Box::new(HirType::Erased),
    ))
}

fn walking(name: &str) -> Named {
    Named {
        name: name.to_owned(),
        walks: true,
    }
}

/// The writer of an erased value, as a call names it.
pub(super) fn any() -> Named {
    walking(ANY)
}

pub(super) const fn any_plan() -> Plan {
    Plan::present(Value::Any {
        absent: Absent::Impossible,
    })
}

/// What every writer that walks calls.
pub(super) fn state() -> impl Iterator<Item = (&'static str, Shape)> {
    [
        (ENTER, Shape::Walk(Part::Enter)),
        (CIRCULAR, Shape::Walk(Part::Circular)),
    ]
    .into_iter()
}

/// What writing an erased value calls.
pub(super) fn erased() -> impl Iterator<Item = (&'static str, Shape)> {
    [
        (ANY, Shape::Walk(Part::Any)),
        (ANY_OBJECT, Shape::Walk(Part::AnyObject(Vec::new()))),
        (ANY_ARRAY, Shape::Walk(Part::AnyArray)),
        (
            ANY_TABLE,
            Shape::Table {
                element: any_plan(),
            },
        ),
    ]
    .into_iter()
}

/// The object types an erased value of the program may be an instance of:
/// what the program makes that a type it erases can hold. An array's elements
/// and a table's values are read back erased, so theirs count too.
pub(super) fn erasable(builder: &FuncBuilder<'_>, lowered: &Lowered) -> Vec<TypeId> {
    fn faces(ty: &HirType, found: &mut BTreeSet<TypeId>) {
        match ty {
            HirType::Managed(ManagedType::Object(ty)) => {
                found.insert(*ty);
            }
            HirType::Managed(ManagedType::Array(inner) | ManagedType::Table(_, inner))
            | HirType::PossiblyUndefined(inner) => faces(inner, found),
            _ => {}
        }
    }
    let mut erased = BTreeSet::new();
    // The writer worklist runs before the readers' bodies are generated.
    // These parsed layouts can still arrive through an erased field or array.
    let mut made: BTreeSet<_> = lowered
        .arrivals
        .json_readers
        .iter()
        .filter_map(super::super::json_parse::Reader::observed_layout)
        .collect();
    for func in &lowered.program.funcs {
        for op in &func.values {
            if let OpKind::Erase { value, .. } = op.kind {
                faces(&func.values[value.0 as usize].ty, &mut erased);
            }
            if let Some(ty) = made_class(op) {
                if ty.0 < SYNTHETIC_TYPE_FLOOR {
                    made.insert(ty);
                } else if crate::hir::is_json_record(ty) {
                    made.insert(TypeId(ty.0 - crate::hir::SYNTHETIC_JSON_RECORDS));
                }
            }
        }
    }
    // A type that states no members (`object`) holds any object.
    let anything = erased.iter().any(|face| {
        face.0 < SYNTHETIC_TYPE_FLOOR
            && !matches!(
                builder
                    .snapshot
                    .types
                    .get(face.0 as usize)
                    .map(|record| &record.kind),
                Some(TypeKind::Object { .. } | TypeKind::Tuple(_) | TypeKind::Function(_))
            )
    });
    if anything {
        return made.into_iter().collect();
    }
    let mut holds: BTreeSet<TypeId> = erased.clone();
    for &face in &erased {
        if face.0 < SYNTHETIC_TYPE_FLOOR {
            holds.extend(
                builder
                    .hierarchy
                    .access_families
                    .structural_owners(builder, face),
            );
        }
    }
    made.into_iter()
        .filter(|ty| {
            holds.contains(ty)
                || erased
                    .iter()
                    .any(|face| builder.hierarchy.descends(*ty, *face))
        })
        .collect()
}

impl FuncBuilder<'_> {
    /// Each of `owners` with its writer, or why it has none. Two laid out
    /// alike are one layout once objects merge: one arm, which refuses where
    /// they would write differently. A class of errors has an arm of its own.
    pub(super) fn json_arms(&mut self, at: NodeId, owners: &[TypeId]) -> Vec<Arm> {
        let mut arms: Vec<Arm> = Vec::with_capacity(owners.len());
        let mut planned: Vec<(usize, crate::hir::Layout, Vec<super::Member>)> = Vec::new();
        for &owner in owners {
            match self.json_owner_plan(at, owner) {
                Ok((named, layout, members)) => {
                    let alike = planned.iter().find(|(arm, laid, _)| {
                        laid.same_shape(&layout.fields, &layout.methods, layout.base)
                            && !self.keys_told_apart(arms[*arm].0, owner)
                    });
                    if let Some((arm, _, written)) = alike {
                        if !super::same_members(written, &members) {
                            arms[*arm].1 = Err(format!(
                                "objects of two types laid out alike that write differently \
                                 ({} and {})",
                                crate::hir::lower::describe(self.snapshot, arms[*arm].0),
                                crate::hir::lower::describe(self.snapshot, owner)
                            ));
                        }
                    } else {
                        planned.push((arms.len(), layout, members));
                        arms.push((owner, Ok(named)));
                    }
                }
                Err(why) => arms.push((owner, Err(why))),
            }
        }
        arms
    }

    /// The state of a walk nothing has entered.
    pub(super) fn json_walk_state(&mut self, origin: &Origin) -> ValueId {
        let one = self.push(OpKind::ConstFloat(1.0), HirType::NUMBER, origin.clone());
        let state = self.push(
            OpKind::ArrayNew {
                length: one,
                fill: ArrayFill::Filled,
                region: None,
            },
            state_type(),
            origin.clone(),
        );
        let none = self.push(OpKind::ConstUndefined, HirType::Erased, origin.clone());
        self.json_state_set(state, 0.0, none, origin);
        state
    }

    fn json_state_set(&mut self, state: ValueId, at: f64, value: ValueId, origin: &Origin) {
        let index = self.push(OpKind::ConstFloat(at), HirType::NUMBER, origin.clone());
        self.json_slot_set(state, index, value, origin);
    }

    fn json_slot_set(&mut self, state: ValueId, index: ValueId, value: ValueId, origin: &Origin) {
        self.push(
            OpKind::ArraySet {
                array: state,
                index,
                value,
                checked: true,
            },
            HirType::Void,
            origin.clone(),
        );
    }

    fn json_slot(&mut self, state: ValueId, index: ValueId, cx: &Cx) -> ValueId {
        self.push(
            OpKind::ArrayGet {
                array: state,
                index,
                checked: true,
            },
            HirType::Erased,
            cx.origin.clone(),
        )
    }

    /// Leave `text` as the walk's failure, if it has none yet: the walk goes on
    /// past one, and JavaScript throws the first.
    pub(super) fn json_fail_text(&mut self, text: &str, cx: &Cx) {
        let Some(state) = cx.walk else { return };
        let first = self.json_number(0.0, cx);
        let failure = self.json_slot(state, first, cx);
        let failed = self.json_has_tag(failure, tags::STRING, cx);
        let (fails, passes) = (self.new_block(), self.new_block());
        self.json_branch(failed, (passes, Vec::new()), (fails, Vec::new()));
        self.switch_to(fails);
        let message = self.json_constant(text, cx);
        self.json_state_set(state, 0.0, message, &cx.origin);
        self.json_jump(passes, Vec::new());
        self.switch_to(passes);
    }

    /// `text`, erased.
    fn json_constant(&mut self, text: &str, cx: &Cx) -> ValueId {
        let text = self.push(
            OpKind::ConstString(text.to_owned().into()),
            STRING,
            cx.origin.clone(),
        );
        self.json_erase(text, Absent::Impossible, cx)
    }

    /// Throw the `TypeError` a walk left, if it left one.
    pub(super) fn throw_walk_failure(&mut self, at: NodeId, cx: &Cx) -> Result<(), Diagnostic> {
        let Some(state) = cx.walk else {
            return Ok(());
        };
        let first = self.json_number(0.0, cx);
        let failure = self.json_slot(state, first, cx);
        let failed = self.json_has_tag(failure, tags::STRING, cx);
        let (throws, passes) = (self.new_block(), self.new_block());
        self.json_branch(failed, (throws, Vec::new()), (passes, Vec::new()));
        self.switch_to(throws);
        let message = self.push(OpKind::unerase(failure), STRING, cx.origin.clone());
        self.throw_provided_error_text(at, "TypeError", message)?;
        self.switch_to(passes);
        Ok(())
    }

    /// Only JSON's circular-structure `TypeError` becomes a console diagnostic.
    pub(super) fn json_console_walk_failure(
        &mut self,
        site: NodeId,
        written: ValueId,
        cx: &Cx,
    ) -> Result<ValueId, Diagnostic> {
        let Some(state) = cx.walk else {
            return Ok(written);
        };
        let first = self.json_number(0.0, cx);
        let failure = self.json_slot(state, first, cx);
        let failed = self.json_has_tag(failure, tags::STRING, cx);
        let (error, join) = (self.new_block(), self.new_block());
        self.json_branch(failed, (error, Vec::new()), (join, vec![written]));
        self.switch_to(error);
        let message = self.push(OpKind::unerase(failure), STRING, cx.origin.clone());
        let prefix = self.push(
            OpKind::ConstString("Converting circular structure to JSON".into()),
            STRING,
            cx.origin.clone(),
        );
        let offset = self.json_number(0.0, cx);
        let circular = self.call_runtime(
            "nts_str_starts_with_at",
            vec![message, prefix, offset],
            HirType::Bool,
            &cx.origin,
        );
        let (cycle, throws) = (self.new_block(), self.new_block());
        self.json_branch(circular, (cycle, Vec::new()), (throws, Vec::new()));
        self.switch_to(throws);
        self.throw_provided_error_text(site, "TypeError", message)?;
        self.switch_to(cycle);
        let rendered = self.push(
            OpKind::ConstString("[Circular]".into()),
            STRING,
            cx.origin.clone(),
        );
        self.json_jump(join, vec![rendered]);
        let result = self.push_block_param(join, STRING, cx.origin.clone());
        self.switch_to(join);
        Ok(result)
    }

    /// Stop by name where `cond` holds.
    pub(super) fn json_stops_where(&mut self, cond: ValueId, what: &str, cx: &Cx) {
        let (stops, passes) = (self.new_block(), self.new_block());
        self.json_branch(cond, (stops, Vec::new()), (passes, Vec::new()));
        self.switch_to(stops);
        self.json_stop(what, cx);
        self.switch_to(passes);
    }

    /// Stop by name, ending the block.
    pub(super) fn json_stop(&mut self, what: &str, cx: &Cx) {
        self.stop_by_name(what, &cx.origin);
    }

    /// `body`, with `container` open while it runs where the writer walks;
    /// `out` as it was where the container closes a cycle.
    pub(super) fn json_entered(
        &mut self,
        out: ValueId,
        container: ValueId,
        constructor: &str,
        cx: &Cx,
        body: impl FnOnce(&mut Self, ValueId) -> ValueId,
    ) -> ValueId {
        let Some(state) = cx.walk else {
            return body(self, out);
        };
        let erased = self.json_erase(container, Absent::Impossible, cx);
        let name = self.json_constant(constructor, cx);
        let entered = self.push(
            OpKind::Call {
                callee: Callee::Direct(ENTER.to_owned()),
                args: vec![state, erased, name],
                frame: None,
            },
            HirType::Bool,
            cx.origin.clone(),
        );
        self.json_either(
            out,
            entered,
            cx,
            |this, out| {
                let written = body(this, out);
                let open = this.push(OpKind::Length(state), HirType::NUMBER, cx.origin.clone());
                let left = this.json_add(open, -LEVEL, cx);
                this.runtime_call(
                    "nts_array_set_length_value",
                    vec![state, left],
                    HirType::Void,
                    cx.origin.clone(),
                );
                written
            },
            |_, out| out,
        )
    }

    /// The open container's member `name` is being written.
    pub(super) fn json_at_key(&mut self, name: &str, cx: &Cx) {
        let key = self.json_constant(name, cx);
        self.json_at(key, cx);
    }

    /// The open container's key `key`, erased, is being written.
    pub(super) fn json_at(&mut self, key: ValueId, cx: &Cx) {
        let Some(state) = cx.walk else { return };
        let open = self.push(OpKind::Length(state), HirType::NUMBER, cx.origin.clone());
        let last = self.json_add(open, -1.0, cx);
        self.json_slot_set(state, last, key, &cx.origin);
    }

    /// One function of a walk.
    pub(super) fn lower_json_walk(
        &mut self,
        name: &str,
        part: &Part,
        origin: &Origin,
    ) -> crate::hir::Func {
        let (params, returns): (Vec<(&str, HirType)>, HirType) = match part {
            Part::Any | Part::AnyObject(_) | Part::AnyArray => (
                vec![
                    ("out", STRING),
                    ("value", HirType::Erased),
                    ("walk", state_type()),
                ],
                STRING,
            ),
            Part::Enter => (
                vec![
                    ("walk", state_type()),
                    ("container", HirType::Erased),
                    ("constructor", HirType::Erased),
                ],
                HirType::Bool,
            ),
            Part::Circular => (
                vec![("walk", state_type()), ("start", HirType::NUMBER)],
                HirType::Void,
            ),
        };
        let values: Vec<ValueId> = params
            .iter()
            .zip(0u32..)
            .map(|((_, ty), at)| self.push(OpKind::Param(at), ty.clone(), origin.clone()))
            .collect();
        let cx = |walk: ValueId| Cx {
            origin: origin.clone(),
            walk: Some(walk),
            indent: None,
        };
        match part {
            Part::Any => {
                let cx = cx(values[2]);
                let written = self.json_any_body(values[0], values[1], &cx);
                self.terminate(Terminator::Return(Some(written)));
            }
            Part::AnyObject(arms) => {
                let cx = cx(values[2]);
                let written = self.json_any_object_body(values[0], values[1], arms, &cx);
                self.terminate(Terminator::Return(Some(written)));
            }
            Part::AnyArray => {
                let cx = cx(values[2]);
                let array = values[1];
                let written = self.json_entered(values[0], array, "Array", &cx, |this, out| {
                    this.json_any_array_body(out, array, &cx)
                });
                self.terminate(Terminator::Return(Some(written)));
            }
            Part::Enter => self.json_enter_body(values[1], values[2], &cx(values[0])),
            Part::Circular => self.json_circular_body(values[1], &cx(values[0])),
        }
        let params = params
            .iter()
            .map(|(name, ty)| json_param(name, ty, origin))
            .collect();
        self.finish(name.to_owned(), params, returns, origin.clone(), false)
    }

    /// An erased value by its tag. What an object omits -- `undefined`, a
    /// function, a symbol -- is tested before a member calls this, so here it
    /// is an array's element, which writes it `null`.
    fn json_any_body(&mut self, out: ValueId, value: ValueId, cx: &Cx) -> ValueId {
        let held = |this: &mut Self, out: ValueId, have: HirType, how: &Value| {
            let read = this.push(OpKind::unerase(value), have, cx.origin.clone());
            this.json_write(out, read, how, cx)
        };
        let string = self.json_has_tag(value, tags::STRING, cx);
        self.json_either(
            out,
            string,
            cx,
            |this, out| held(this, out, STRING, &Value::String),
            |this, out| {
                let number = this.json_has_tag(value, tags::NUMBER, cx);
                this.json_either(
                    out,
                    number,
                    cx,
                    |this, out| held(this, out, HirType::NUMBER, &Value::Number),
                    |this, out| {
                        let object = this.json_has_tag(value, tags::OBJECT, cx);
                        this.json_either(
                            out,
                            object,
                            cx,
                            |this, out| this.json_call(&walking(ANY_OBJECT), out, value, cx),
                            |this, out| {
                                let boolean = this.json_has_tag(value, tags::BOOLEAN, cx);
                                this.json_either(
                                    out,
                                    boolean,
                                    cx,
                                    |this, out| held(this, out, HirType::Bool, &Value::Bool),
                                    |this, out| this.json_any_rest(out, value, cx),
                                )
                            },
                        )
                    },
                )
            },
        )
    }

    /// The tags past the four JSON writes: a bigint throws, a foreign object
    /// stops by name, and the rest write `null`.
    fn json_any_rest(&mut self, out: ValueId, value: ValueId, cx: &Cx) -> ValueId {
        let bigint = self.json_has_tag(value, tags::BIGINT, cx);
        self.json_either(
            out,
            bigint,
            cx,
            |this, out| this.json_write(out, value, &Value::BigInt, cx),
            |this, out| {
                let tag_type = HirType::Int {
                    bits: 32,
                    signed: false,
                };
                let tag = this.push(OpKind::TagOf { value }, tag_type.clone(), cx.origin.clone());
                let first = this.push(
                    OpKind::ConstInt(i128::from(tags::HANDLE_BLOCK)),
                    tag_type,
                    cx.origin.clone(),
                );
                let foreign = this.push(
                    OpKind::Binary {
                        op: BinOp::Ge,
                        lhs: tag,
                        rhs: first,
                    },
                    HirType::Bool,
                    cx.origin.clone(),
                );
                this.json_stops_where(foreign, "`JSON.stringify` of a foreign object", cx);
                this.json_text(out, "null", cx)
            },
        )
    }

    /// An erased object: by its layout where the program lays it out, else by
    /// which of the runtime's own objects it is.
    fn json_any_object_body(
        &mut self,
        out: ValueId,
        value: ValueId,
        arms: &[Arm],
        cx: &Cx,
    ) -> ValueId {
        let end = self.new_block();
        let ended = self.push_block_param(end, STRING, cx.origin.clone());
        self.json_layout_tests(out, value, arms, end, cx);
        let array = self.runtime_call(
            "nts_is_array",
            vec![value],
            HirType::Bool,
            cx.origin.clone(),
        );
        self.json_arm(array, end, |this| {
            this.json_call(&walking(ANY_ARRAY), out, value, cx)
        });
        let key = self.json_constant("", cx);
        let cursor = HirType::Int {
            bits: 32,
            signed: true,
        };
        let member = self.runtime_call(
            "nts_table_membership",
            vec![value, key],
            cursor.clone(),
            cx.origin.clone(),
        );
        let zero = self.push(OpKind::ConstInt(0), cursor, cx.origin.clone());
        let is_table = self.push(
            OpKind::Binary {
                op: BinOp::Ge,
                lhs: member,
                rhs: zero,
            },
            HirType::Bool,
            cx.origin.clone(),
        );
        self.json_arm(is_table, end, |this| {
            let read = this.push(OpKind::unerase(value), table(), cx.origin.clone());
            this.json_call(&walking(ANY_TABLE), out, read, cx)
        });
        // None has an own enumerable property.
        for test in [
            "nts_is_map",
            "nts_is_set",
            "nts_is_promise",
            "nts_is_regexp",
        ] {
            let is = self.runtime_call(test, vec![value], HirType::Bool, cx.origin.clone());
            self.json_arm(is, end, |this| this.json_text(out, "{}", cx));
        }
        self.json_stop(
            "`JSON.stringify` of an erased value that is an object it has no writer for",
            cx,
        );
        self.switch_to(end);
        ended
    }

    /// `written`, to `end`, where `cond` holds; the builder is left where it
    /// does not.
    pub(super) fn json_arm(
        &mut self,
        cond: ValueId,
        end: crate::hir::BlockId,
        written: impl FnOnce(&mut Self) -> ValueId,
    ) {
        let (arm, next) = (self.new_block(), self.new_block());
        self.json_branch(cond, (arm, Vec::new()), (next, Vec::new()));
        self.switch_to(arm);
        let written = written(self);
        self.json_jump(end, vec![written]);
        self.switch_to(next);
    }

    /// Each arm's layout tested in turn, the first that matches written by its
    /// own writer; the builder is left where none matches. A class is tested
    /// before the class it extends: the JVM's test of a class is its
    /// `instanceof`, which a subclass's object passes.
    pub(super) fn json_layout_tests(
        &mut self,
        out: ValueId,
        erased: ValueId,
        arms: &[Arm],
        end: crate::hir::BlockId,
        cx: &Cx,
    ) {
        let mut ordered: Vec<&Arm> = Vec::with_capacity(arms.len());
        for arm in arms {
            let at = ordered
                .iter()
                .position(|(earlier, _)| self.hierarchy.descends_from(arm.0, *earlier))
                .unwrap_or(ordered.len());
            ordered.insert(at, arm);
        }
        self.errors_first(&mut ordered, |(owner, _)| *owner);
        for (owner, writer) in ordered {
            let (classes, test) = self.keys_test(*owner);
            let is = self.push(
                OpKind::InstanceOf {
                    value: erased,
                    classes,
                    test,
                },
                HirType::Bool,
                cx.origin.clone(),
            );
            match writer {
                Ok(writer) => self.json_arm(is, end, |this| {
                    let object = this.push(
                        OpKind::unerase(erased),
                        HirType::Managed(ManagedType::Object(*owner)),
                        cx.origin.clone(),
                    );
                    this.json_call(writer, out, object, cx)
                }),
                Err(why) => self.json_stops_where(is, &format!("`JSON.stringify` of {why}"), cx),
            }
        }
    }

    fn json_any_array_body(&mut self, out: ValueId, array: ValueId, cx: &Cx) -> ValueId {
        let count = HirType::Int {
            bits: 32,
            signed: false,
        };
        let length = self.runtime_call("nts_array_length", vec![array], count, cx.origin.clone());
        let length = self.push(OpKind::Convert(length), HirType::NUMBER, cx.origin.clone());
        let null_slot = self.null_slot(None, &cx.origin);
        self.json_elements(out, length, &any_plan(), cx, |this, index| {
            this.runtime_call(
                "nts_array_element",
                vec![array, index, null_slot],
                HirType::Erased,
                cx.origin.clone(),
            )
        })
    }

    /// `{`, each entry the table holds that is not one JSON omits, `}`: in the
    /// order `Object.keys` answers its keys.
    pub(super) fn json_table_body(
        &mut self,
        out: ValueId,
        entries: ValueId,
        element: &Plan,
        cx: &Cx,
    ) -> ValueId {
        self.json_keyed_body(out, entries, element, cx, |lower, _, erased_key| {
            lower.keyed_call(
                "nts_map_get",
                &table(),
                vec![entries, erased_key],
                HirType::Erased,
                cx.origin.clone(),
            )
        })
    }

    pub(super) fn json_keyed_body(
        &mut self,
        out: ValueId,
        entries: ValueId,
        element: &Plan,
        cx: &Cx,
        read: impl FnOnce(&mut Self, ValueId, ValueId) -> ValueId,
    ) -> ValueId {
        let opened = self.json_text(out, "{", cx);
        let keys = self.json_record_keys(entries, &cx.origin);
        let length = self.push(OpKind::Length(keys), HirType::NUMBER, cx.origin.clone());
        let zero = self.json_number(0.0, cx);
        let nothing = self.push(OpKind::ConstBool(false), HirType::Bool, cx.origin.clone());
        let head = self.new_block();
        let head_out = self.push_block_param(head, STRING, cx.origin.clone());
        let at = self.push_block_param(head, HirType::NUMBER, cx.origin.clone());
        let wrote = self.push_block_param(head, HirType::Bool, cx.origin.clone());
        let (body, written, done) = (self.new_block(), self.new_block(), self.new_block());
        self.json_jump(head, vec![opened, zero, nothing]);

        self.switch_to(head);
        let more = self.json_binary(BinOp::Lt, at, length, cx);
        self.json_branch(more, (body, Vec::new()), (done, Vec::new()));

        self.switch_to(body);
        let key = self.push(
            OpKind::ArrayGet {
                array: keys,
                index: at,
                checked: true,
            },
            STRING,
            cx.origin.clone(),
        );
        let erased_key = self.json_erase(key, Absent::Impossible, cx);
        let value = read(self, key, erased_key);
        let next = self.json_add(at, 1.0, cx);
        self.json_sort_an_entry(
            value,
            element,
            cx,
            written,
            (head, vec![head_out, next, wrote]),
        );

        self.switch_to(written);
        let separated = self.json_key(head_out, &mut String::new(), Wrote::Flag(wrote), "", cx);
        let quoted = self.json_write(separated, key, &Value::String, cx);
        let colon = if cx.indent.is_some() { ": " } else { ":" };
        let keyed = self.json_text(quoted, colon, cx);
        if element.nests() {
            self.json_at(erased_key, cx);
        }
        let after = self.json_write_held(keyed, value, element, Undefined::Tested, cx);
        let something = self.push(OpKind::ConstBool(true), HirType::Bool, cx.origin.clone());
        self.json_jump(head, vec![after, next, something]);

        self.switch_to(done);
        self.json_close(head_out, &mut String::new(), Wrote::Flag(wrote), '}', cx)
    }

    /// Go to `skipped` where `value`, a table's entry, is one an object omits,
    /// and to `written` where `element` writes it.
    ///
    /// A `Record<string, number>` is a `Record<string, unknown>` too, and any
    /// value is written to it through that view, so an entry that is not of
    /// the kind `element` reads stops by name. The kind is asked first: an
    /// entry that has it is asked nothing about absences here.
    fn json_sort_an_entry(
        &mut self,
        value: ValueId,
        element: &Plan,
        cx: &Cx,
        written: BlockId,
        skipped: (BlockId, Vec<ValueId>),
    ) {
        let kind = match &element.held {
            // An object's dispatcher asks its layout.
            Held::Erased { have, .. } if !matches!(element.value, Value::Object { .. }) => {
                claims::claimed_tag(have)
            }
            _ => None,
        };
        let Some(kind) = kind else {
            let omitted = self.json_is_omitted(value, element, cx);
            self.json_branch(omitted, skipped, (written, Vec::new()));
            return;
        };
        let (other, there) = (self.new_block(), self.new_block());
        let fits = self.json_has_tag(value, kind, cx);
        self.json_branch(fits, (written, Vec::new()), (other, Vec::new()));
        self.switch_to(other);
        let omitted = self.json_is_omitted(value, element, cx);
        self.json_branch(omitted, skipped, (there, Vec::new()));
        self.switch_to(there);
        if matches!(element.held, Held::Erased { nullable: true, .. }) {
            let null = self.json_has_tag(value, tags::NULL, cx);
            let stops = self.new_block();
            self.json_branch(null, (written, Vec::new()), (stops, Vec::new()));
            self.switch_to(stops);
        }
        self.json_stop(
            "`JSON.stringify` of a table with an entry its type does not say it has",
            cx,
        );
    }

    /// `(walk, container, constructor) => entered`.
    fn json_enter_body(&mut self, container: ValueId, constructor: ValueId, cx: &Cx) {
        let Some(state) = cx.walk else { return };
        let (seen, clear) = (self.new_block(), self.new_block());
        let first = self.json_number(0.0, cx);
        let failure = self.json_slot(state, first, cx);
        let failed = self.json_has_tag(failure, tags::STRING, cx);
        self.json_branch(failed, (seen, Vec::new()), (clear, Vec::new()));
        self.switch_to(seen);
        let no = self.push(OpKind::ConstBool(false), HirType::Bool, cx.origin.clone());
        self.terminate(Terminator::Return(Some(no)));

        self.switch_to(clear);
        let open = self.push(OpKind::Length(state), HirType::NUMBER, cx.origin.clone());
        let bottom = self.json_number(1.0, cx);
        let head = self.new_block();
        let at = self.push_block_param(head, HirType::NUMBER, cx.origin.clone());
        let (body, cycle, enters) = (self.new_block(), self.new_block(), self.new_block());
        self.json_jump(head, vec![bottom]);
        self.switch_to(head);
        let more = self.json_binary(BinOp::Lt, at, open, cx);
        self.json_branch(more, (body, Vec::new()), (enters, Vec::new()));
        self.switch_to(body);
        let one = self.json_slot(state, at, cx);
        let same = self.json_binary(BinOp::Eq, one, container, cx);
        let next = self.json_add(at, LEVEL, cx);
        self.json_branch(same, (cycle, Vec::new()), (head, vec![next]));

        self.switch_to(cycle);
        self.push(
            OpKind::Call {
                callee: Callee::Direct(CIRCULAR.to_owned()),
                args: vec![state, at],
                frame: None,
            },
            HirType::Void,
            cx.origin.clone(),
        );
        let no = self.push(OpKind::ConstBool(false), HirType::Bool, cx.origin.clone());
        self.terminate(Terminator::Return(Some(no)));

        self.switch_to(enters);
        let none = self.push(OpKind::ConstUndefined, HirType::Erased, cx.origin.clone());
        for slot in [container, constructor, none] {
            self.runtime_call(
                "nts_array_push_value",
                vec![state, slot],
                HirType::NUMBER,
                cx.origin.clone(),
            );
        }
        let yes = self.push(OpKind::ConstBool(true), HirType::Bool, cx.origin.clone());
        self.terminate(Terminator::Return(Some(yes)));
    }

    /// `(walk, start)`: V8's message for a cycle back to the container at
    /// `start`, in the state's first slot.
    fn json_circular_body(&mut self, start: ValueId, cx: &Cx) {
        let Some(state) = cx.walk else { return };
        let open = self.push(OpKind::Length(state), HirType::NUMBER, cx.origin.clone());
        let empty = self.push(OpKind::ConstString("".into()), STRING, cx.origin.clone());
        let text = self.json_text(
            empty,
            "Converting circular structure to JSON\n    --> starting at object with constructor '",
            cx,
        );
        let text = self.json_constructor_at(text, start, cx);
        let after = self.json_add(start, LEVEL, cx);
        let head = self.new_block();
        let head_text = self.push_block_param(head, STRING, cx.origin.clone());
        let at = self.push_block_param(head, HirType::NUMBER, cx.origin.clone());
        let (body, closes) = (self.new_block(), self.new_block());
        self.json_jump(head, vec![text, after]);

        self.switch_to(head);
        let more = self.json_binary(BinOp::Lt, at, open, cx);
        self.json_branch(more, (body, Vec::new()), (closes, Vec::new()));

        // The first two after the start, and the last; one `...` for the rest.
        self.switch_to(body);
        let next = self.json_add(at, LEVEL, cx);
        let elided = self.json_add(start, LEVEL * (NAMED_BEFORE + 1.0), cx);
        let early = self.json_binary(BinOp::Lt, at, elided, cx);
        let last = self.json_binary(BinOp::Ge, next, open, cx);
        let named = self.bool_join(early, last, true, &cx.origin);
        let line = self.json_either(
            head_text,
            named,
            cx,
            |this, text| {
                let text = this.json_text(text, "\n    |     ", cx);
                let key = this.json_add(at, -1.0, cx);
                let text = this.json_key_at(text, key, cx);
                let text = this.json_text(text, " -> object with constructor '", cx);
                this.json_constructor_at(text, at, cx)
            },
            |this, text| {
                let first = this.json_binary(BinOp::Eq, at, elided, cx);
                this.json_either(
                    text,
                    first,
                    cx,
                    |this, text| this.json_text(text, "\n    |     ...", cx),
                    |_, text| text,
                )
            },
        );
        self.json_jump(head, vec![line, next]);

        self.switch_to(closes);
        let text = self.json_text(head_text, "\n    --- ", cx);
        let key = self.json_add(open, -1.0, cx);
        let text = self.json_key_at(text, key, cx);
        let text = self.json_text(text, " closes the circle", cx);
        // Keys can be long enough that naming them passes the string limit.
        let refused = self.push(OpKind::RefusedString, STRING, cx.origin.clone());
        let past = self.json_binary(BinOp::Eq, text, refused, cx);
        let (short, whole, leaves) = (self.new_block(), self.new_block(), self.new_block());
        let message = self.push_block_param(leaves, STRING, cx.origin.clone());
        self.json_branch(past, (short, Vec::new()), (whole, Vec::new()));
        self.switch_to(short);
        let brief = self.push(
            OpKind::ConstString("Converting circular structure to JSON".into()),
            STRING,
            cx.origin.clone(),
        );
        self.json_jump(leaves, vec![brief]);
        self.switch_to(whole);
        self.json_jump(leaves, vec![text]);
        self.switch_to(leaves);
        let message = self.json_erase(message, Absent::Impossible, cx);
        self.json_state_set(state, 0.0, message, &cx.origin);
        self.terminate(Terminator::Return(None));
    }

    /// `text`, the constructor's name of the open container at `at`, and `'`.
    fn json_constructor_at(&mut self, text: ValueId, at: ValueId, cx: &Cx) -> ValueId {
        let Some(state) = cx.walk else { return text };
        let slot = self.json_add(at, 1.0, cx);
        let name = self.json_slot(state, slot, cx);
        let name = self.push(OpKind::unerase(name), STRING, cx.origin.clone());
        let text = self.json_concat(text, name, cx);
        self.json_text(text, "'", cx)
    }

    /// `text` and the key in slot `slot`: `property 'a'`, or `index 0`.
    fn json_key_at(&mut self, text: ValueId, slot: ValueId, cx: &Cx) -> ValueId {
        let Some(state) = cx.walk else { return text };
        let key = self.json_slot(state, slot, cx);
        let index = self.json_has_tag(key, tags::NUMBER, cx);
        self.json_either(
            text,
            index,
            cx,
            |this, text| {
                let text = this.json_text(text, "index ", cx);
                let index = this.push(OpKind::unerase(key), HirType::NUMBER, cx.origin.clone());
                let digits = this.runtime_call(
                    "nts_number_to_string",
                    vec![index],
                    STRING,
                    cx.origin.clone(),
                );
                this.json_concat(text, digits, cx)
            },
            |this, text| {
                let text = this.json_text(text, "property '", cx);
                let name = this.push(OpKind::unerase(key), STRING, cx.origin.clone());
                let text = this.json_concat(text, name, cx);
                this.json_text(text, "'", cx)
            },
        )
    }
}
