//! The own enumerable keys of an object with a fixed layout: which there are,
//! in what order, and which of them a given object has.
//!
//! JavaScript lists an object's keys in the order they were added. A layout has
//! one order, so a layout can answer only where every object of the type was
//! given its keys in that order ([`FuncBuilder::keys_in_layout_order`]). That is
//! a fact about the program, and `JSON.stringify` and `Object`'s own-key statics
//! ask it the same way.
//!
//! Which of them an object *has* is a fact about the object where a property is
//! optional: its presence bit ([`crate::hir::presence`]).

use super::{
    ArrayFill, BinOp, Declares, Diagnostic, Enumerated, FuncBuilder, HirType, Layout, ManagedType,
    NodeId, OpKind, Origin, PRESENCE_INDEX, PropertyKey, Terminator, TypeId, TypeKind, ValueId,
    interfaces, object_builtins::property_order, syntax,
};

/// One own enumerable key.
pub(super) struct OwnKey {
    pub(super) from: Enumerated,
    pub(super) name: String,
    /// The presence bit that says whether the object has it, for a key whose
    /// type does not.
    bit: Option<u32>,
}

/// The keys of an array index, which come first and ascending whatever the
/// order they were added in.
fn is_array_index(name: &str) -> bool {
    name.parse::<u32>()
        .is_ok_and(|index| index != u32::MAX && index.to_string() == name)
}

/// The optional properties an enumeration of keys asks about, added to `keys`:
/// each one's presence bit is kept by every write of it.
///
/// From the checker's type of what is enumerated. A key this misses, such as
/// one of a generic's type argument, is refused where the enumeration is
/// lowered ([`FuncBuilder::own_keys`]), never answered from a bit nobody wrote.
pub(super) fn enumerated_optional_keys(
    probe: &FuncBuilder,
    keys: &mut rustc_hash::FxHashSet<String>,
) {
    for at in 0..probe.snapshot.nodes.len() {
        let id = NodeId(u32::try_from(at).unwrap_or(u32::MAX));
        let enumerated = if probe.kind_of(id) == Some(syntax::FOR_IN_STATEMENT) {
            probe.children(id).get(1).copied()
        } else {
            probe.call_site(id).and_then(|site| {
                let (global, member) = probe.builtin_global_member(site.callee)?;
                (global.name == "Object"
                    && matches!(member.as_str(), "keys" | "values" | "entries"))
                .then(|| site.arguments(probe).first().copied())
                .flatten()
            })
        };
        let Some(TypeKind::Object { properties }) = enumerated
            .and_then(|node| probe.snapshot.node_types.get(&node))
            .map(|&ty| probe.class_behind(ty))
            .and_then(|ty| probe.snapshot.types.get(ty.0 as usize))
            .map(|record| &record.kind)
        else {
            continue;
        };
        keys.extend(
            properties
                .iter()
                .filter(|property| property.optional)
                .filter_map(|property| property.name.public_name().map(str::to_owned)),
        );
    }
}

impl FuncBuilder<'_> {
    /// The own enumerable keys of `argument`, in the order JavaScript lists
    /// them.
    pub(super) fn own_keys(
        &mut self,
        id: NodeId,
        argument: NodeId,
    ) -> Result<(TypeId, Layout, Vec<OwnKey>), Diagnostic> {
        let (owner, layout) = self.own_layout(id, argument)?;
        let enumerable = self.enumerable_fields(owner, &layout);
        let enumerable = self
            .without_an_errors_own(owner, enumerable)
            .map_err(|why| {
                self.unsupported(id, &format!("an `Object` static or `for...in` over {why}"))
            })?;
        let enumerable = self.as_that_literal_writes_them(argument, enumerable);
        let optional = |name: &str| {
            self.declares(owner, &PropertyKey::Name(name.to_owned())) == Declares::Optionally
        };
        if enumerable.iter().any(|(_, name)| optional(name)) {
            self.keys_in_layout_order(owner, &layout, &enumerable)
                .map_err(|why| {
                    self.unsupported(id, &format!("an `Object` static or `for...in` over {why}"))
                })?;
        }
        let mut keys = Vec::with_capacity(enumerable.len());
        for (at, name) in property_order(enumerable.iter().map(|(_, name)| name.as_str())) {
            let bit =
                if self.declares(owner, &PropertyKey::Name(name.clone())) == Declares::Optionally {
                    Some(self.enumerated_bit(id, owner, &name)?)
                } else {
                    None
                };
            keys.push(OwnKey {
                from: enumerable[at].0,
                name,
                bit,
            });
        }
        Ok((owner, layout, keys))
    }

    /// `enumerable` without the members `Error` itself declares, where `owner`
    /// is an error: its constructor makes `message`, `cause`, `errors` and
    /// `stack` its instance's own and not enumerable, and `name` is its
    /// prototype's. An assignment can make one of them an ordinary own
    /// property, and a class can declare one; `Err` says so.
    pub(super) fn without_an_errors_own(
        &self,
        owner: TypeId,
        mut enumerable: Vec<(Enumerated, String)>,
    ) -> Result<Vec<(Enumerated, String)>, String> {
        if !self.hierarchy.is_an_error(owner) {
            return Ok(enumerable);
        }
        let own = crate::hir::builtin::error_fields("AggregateError");
        let is_own = |name: &str| {
            name == "stack"
                || own
                    .iter()
                    .any(|field| field.name.public_name() == Some(name))
        };
        for (_, name) in enumerable.iter().filter(|(_, name)| is_own(name)) {
            let written =
                super::interfaces::property(self.snapshot, owner, &PropertyKey::Name(name.clone()))
                    .and_then(|property| property.declaration)
                    .is_some_and(|at| self.node(at).flags & syntax::NODE_FLAGS_AMBIENT == 0);
            if written {
                return Err(format!("an error whose class declares `{name}` itself"));
            }
            if self.added_keys.unknown || self.added_keys.assigned.contains(name) {
                return Err(format!(
                    "an error whose `{name}` the program may assign, which can make it a key"
                ));
            }
        }
        enumerable.retain(|(_, name)| !is_own(name));
        Ok(enumerable)
    }

    /// The presence bit of the optional property `name`, which every write of
    /// it keeps.
    fn enumerated_bit(&self, id: NodeId, owner: TypeId, name: &str) -> Result<u32, Diagnostic> {
        use crate::hir::presence::{BITS, Presence};
        if !self.presence_keys.contains(name) {
            return Err(self.unsupported(
                id,
                &format!(
                    "an enumeration of the optional property `{name}` of a type argument, whose \
                     presence nothing records"
                ),
            ));
        }
        match self.presence_of_key(owner, &PropertyKey::Name(name.to_owned())) {
            Some(Presence::Bit(bit)) => Ok(bit),
            Some(Presence::TooMany { optional }) => Err(self.unsupported(
                id,
                &format!(
                    "an enumeration of the keys of a type with {optional} optional properties -- \
                     an object header records {BITS}"
                ),
            )),
            Some(Presence::Always) | None => Err(self.unsupported(
                id,
                &format!("an enumeration of the optional property `{name}`, which has no slot"),
            )),
        }
    }

    /// An array of `ty` with one element per key `object` has, in order:
    /// `element` makes a key's.
    pub(super) fn array_of_own_keys(
        &mut self,
        object: ValueId,
        keys: Vec<OwnKey>,
        ty: HirType,
        origin: &Origin,
        mut element: impl FnMut(&mut Self, Enumerated, String) -> Result<ValueId, Diagnostic>,
    ) -> Result<ValueId, Diagnostic> {
        // Every key's presence is read before the first element is made: a
        // getter among them may add or remove one, and the list is of the keys
        // there were.
        let mut present = Vec::with_capacity(keys.len());
        for key in &keys {
            present.push(key.bit.map(|bit| self.has_bit(object, bit, origin)));
        }
        let always = present.iter().filter(|held| held.is_none()).count();
        let mut length = self.count_constant(always, origin);
        for held in present.iter().flatten() {
            length = self.one_more_if(length, *held, origin);
        }
        let array = self.push(
            OpKind::ArrayNew {
                length,
                fill: ArrayFill::Holes,
                region: None,
            },
            ty,
            origin.clone(),
        );
        // The position is a constant until the first key an object may lack.
        let mut index = self.count_constant(0, origin);
        let mut settled = Some(0usize);
        for (key, held) in keys.into_iter().zip(present) {
            let join = held.map(|cond| {
                let (then, join) = (self.new_block(), self.new_block());
                self.terminate(Terminator::Branch {
                    cond,
                    then_target: then,
                    then_args: Vec::new(),
                    else_target: join,
                    else_args: vec![index],
                });
                self.switch_to(then);
                join
            });
            let value = element(self, key.from, key.name)?;
            self.push(
                OpKind::ArraySet {
                    array,
                    index,
                    value,
                    checked: false,
                },
                HirType::Void,
                origin.clone(),
            );
            settled = if join.is_some() {
                None
            } else {
                settled.map(|at| at + 1)
            };
            let next = match settled {
                Some(at) => self.count_constant(at, origin),
                None => self.one_more(index, origin),
            };
            index = match join {
                Some(join) => {
                    self.terminate(Terminator::Jump {
                        target: join,
                        args: vec![next],
                    });
                    let after = self.push_block_param(join, HirType::NUMBER, origin.clone());
                    self.switch_to(join);
                    after
                }
                None => next,
            };
        }
        Ok(array)
    }

    fn count_constant(&mut self, count: usize, origin: &Origin) -> ValueId {
        #[allow(clippy::cast_precision_loss)]
        let count = count as f64;
        self.push(OpKind::ConstFloat(count), HirType::NUMBER, origin.clone())
    }

    fn one_more(&mut self, count: ValueId, origin: &Origin) -> ValueId {
        let one = self.count_constant(1, origin);
        self.push(
            OpKind::Binary {
                op: BinOp::Add,
                lhs: count,
                rhs: one,
            },
            HirType::NUMBER,
            origin.clone(),
        )
    }

    /// `held ? count + 1 : count`.
    fn one_more_if(&mut self, count: ValueId, held: ValueId, origin: &Origin) -> ValueId {
        let (then, join) = (self.new_block(), self.new_block());
        self.terminate(Terminator::Branch {
            cond: held,
            then_target: then,
            then_args: Vec::new(),
            else_target: join,
            else_args: vec![count],
        });
        self.switch_to(then);
        let more = self.one_more(count, origin);
        self.terminate(Terminator::Jump {
            target: join,
            args: vec![more],
        });
        let counted = self.push_block_param(join, HirType::NUMBER, origin.clone());
        self.switch_to(join);
        counted
    }

    pub(super) fn has_bit(&mut self, object: ValueId, bit: u32, origin: &Origin) -> ValueId {
        let index = self.push(
            OpKind::ConstInt(i128::from(bit)),
            PRESENCE_INDEX,
            origin.clone(),
        );
        self.call_runtime(
            "nts_presence_has",
            vec![object, index],
            HirType::Bool,
            origin,
        )
    }

    /// Whether every object of the type `object` has its keys in the order
    /// `enumerable` gives, which is its layout's; the reason where one may not.
    ///
    /// A key added to an object that has others goes last. So a property the
    /// program assigns where it may be absent, or deletes and may write again,
    /// is in its place only where that place is last. And a literal that omits
    /// an optional property writes the rest in its own order.
    pub(super) fn keys_in_layout_order(
        &self,
        object: TypeId,
        layout: &Layout,
        enumerable: &[(Enumerated, String)],
    ) -> Result<(), String> {
        let ordered: Vec<&(Enumerated, String)> = enumerable
            .iter()
            .filter(|(_, name)| !is_array_index(name))
            .collect();
        let mut may_be_omitted = false;
        for (at, (from, name)) in ordered.iter().enumerate() {
            if !matches!(from, Enumerated::Slot(_)) {
                continue;
            }
            let last = at + 1 == ordered.len();
            if self.added_keys.deleted.contains(name) && !last {
                return Err(format!(
                    "the property `{name}`, which the program deletes, and a write after that \
                     puts last"
                ));
            }
            let Some(property) =
                interfaces::property(self.snapshot, object, &PropertyKey::Name(name.clone()))
            else {
                continue;
            };
            let constructed = self.defined_at_construction(property)
                || property
                    .declaration
                    .is_some_and(|at| self.kind_of(at) == Some(syntax::PARAMETER));
            if !property.optional || constructed {
                continue;
            }
            may_be_omitted = true;
            if last {
                continue;
            }
            if self.added_keys.unknown {
                return Err(format!(
                    "the optional property `{name}`, where the program adds properties it does \
                     not name (`Object.defineProperty`, `Reflect.set`)"
                ));
            }
            if self.added_keys.assigned.contains(name) {
                return Err(format!(
                    "the optional property `{name}`, which the program assigns where it may \
                     be absent, and JavaScript then puts it last"
                ));
            }
        }
        if may_be_omitted {
            self.literals_in_layout_order(layout)?;
        }
        Ok(())
    }

    /// Every literal writing a subset of the layout's keys writes them in the
    /// layout's order, so an object a literal made without its optional
    /// properties holds the rest in that order too. By name, over every literal
    /// in the program: a literal of another type with the same names counts
    /// too, which refuses more than it must and never less.
    fn literals_in_layout_order(&self, layout: &Layout) -> Result<(), String> {
        let position = |name: &str| {
            layout
                .fields
                .iter()
                .position(|field| field.name.is_name(name))
        };
        let within = |names: &[String]| names.iter().all(|name| position(name).is_some());
        if let Some(disputed) = self
            .written_order
            .disputed
            .iter()
            .find(|names| within(names))
        {
            return Err(format!(
                "an object whose literals write its keys `{}` in more than one order",
                disputed.join("`, `")
            ));
        }
        for (names, written) in &self.written_order.agreed {
            if !within(names) {
                continue;
            }
            let order: Vec<usize> = written
                .iter()
                .filter(|name| !is_array_index(name))
                .filter_map(|name| position(name))
                .collect();
            if order.windows(2).any(|pair| pair[0] > pair[1]) {
                return Err(format!(
                    "an object some literal writes as `{}`, in an order other than its layout's",
                    written.join("`, `")
                ));
            }
        }
        Ok(())
    }

    /// Whether an array of `element` can hold the `undefined` an optional
    /// property may hold while it is there.
    pub(super) fn holds_undefined(&self, element: &HirType) -> bool {
        match element {
            HirType::Erased => true,
            // A pair, `[string, V]`: its second half.
            HirType::Managed(ManagedType::Object(pair)) => self
                .layouts
                .iter()
                .find(|layout| layout.types.contains(pair))
                .and_then(|layout| layout.fields.get(1))
                .is_some_and(|field| field.ty == HirType::Erased),
            _ => false,
        }
    }
}
