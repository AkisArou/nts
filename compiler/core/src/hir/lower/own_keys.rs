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
    Absent, ArrayFill, BinOp, Declares, Diagnostic, Enumerated, FuncBuilder, HirType, Layout,
    ManagedType, NodeId, OpKind, Origin, PRESENCE_INDEX, PropertyKey, Terminator, TypeId, TypeKind,
    ValueId, copied_keys::Lister, interfaces, object_builtins::property_order, syntax,
};

/// One own enumerable key.
pub(super) struct OwnKey {
    pub(super) from: Enumerated,
    pub(super) name: String,
    /// The presence bit that says whether the object has it, for a key whose
    /// type does not.
    pub(super) bit: Option<u32>,
}

/// The own enumerable keys of an object, and the type it is laid out as.
pub(super) struct OwnKeys {
    pub(super) owner: TypeId,
    pub(super) layout: Layout,
    pub(super) keys: Vec<OwnKey>,
}

/// A type an object may be laid out as, with its own keys or why they cannot be
/// listed.
type HeldAs = (TypeId, Result<OwnKeys, Diagnostic>);

/// The keys of an array index, which come first and ascending whatever the
/// order they were added in.
pub(super) fn is_array_index(name: &str) -> bool {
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
    super::inspection::optional_keys(probe, keys);
    for at in 0..probe.snapshot.nodes.len() {
        let id = NodeId(u32::try_from(at).unwrap_or(u32::MAX));
        let enumerated = if probe.kind_of(id) == Some(syntax::FOR_IN_STATEMENT) {
            probe.children(id).get(1).copied()
        } else {
            probe.own_enumeration(id).map(|(argument, _)| argument)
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
    /// The object whose own keys the call `at` lists, and whether it reads their
    /// values too: `Object.keys(o)`, `Object.values(o)` and `Object.entries(o)`.
    pub(super) fn own_enumeration(&self, at: NodeId) -> Option<(NodeId, bool)> {
        let site = self.call_site(at)?;
        let (global, member) = self.builtin_global_member(site.callee)?;
        if global.name != "Object" {
            return None;
        }
        let reads_values = match member.as_str() {
            "keys" => false,
            "values" | "entries" => true,
            _ => return None,
        };
        Some((site.arguments(self).first().copied()?, reads_values))
    }

    /// A single field walk needs the same own keys on every arrival. Reads
    /// additionally need matching storage, even where names and order agree.
    pub(super) fn fixed_own_keys(
        &mut self,
        id: NodeId,
        argument: NodeId,
        object: ValueId,
        reads_values: bool,
    ) -> Option<OwnKeys> {
        if self
            .known_allocation(object)
            .is_some_and(crate::hir::is_json_record)
        {
            return None;
        }
        let own = self.own_keys(id, argument, object).ok()?;
        if self.known_allocation(object).is_none() && !self.json_record_owners(own.owner).is_empty()
        {
            return None;
        }
        if !self
            .held_with_other_keys(id, object, &own, false)
            .ok()?
            .is_empty()
        {
            return None;
        }
        if reads_values && self.known_allocation(object).is_none() {
            for other in self.held_as(own.owner) {
                let Ok(layout) = self.layout_of(id, other) else {
                    continue;
                };
                if !own
                    .layout
                    .same_shape(&layout.fields, &layout.methods, layout.base)
                {
                    return None;
                }
            }
        }
        Some(own)
    }

    /// What `read` makes of the own enumerable keys of `object`, the value of
    /// `argument`, whichever object it is.
    ///
    /// The type an object is held at is a lower bound on it: an instance of a
    /// subclass, or of a class an interface admits, has that class's keys. So
    /// where an object that reaches the type has others
    /// ([`Self::held_with_other_keys`]) its layout is tested, and it is read at
    /// its own. An object that cannot be read there stops by name.
    pub(super) fn over_own_keys(
        &mut self,
        (id, argument): (NodeId, NodeId),
        object: ValueId,
        what: &str,
        ty: &HirType,
        read: impl FnMut(&mut Self, ValueId, OwnKeys) -> Result<ValueId, Diagnostic>,
    ) -> Result<ValueId, Diagnostic> {
        self.over_key_layouts((id, argument), object, what, ty, false, read)
    }

    pub(super) fn over_key_layouts(
        &mut self,
        (id, argument): (NodeId, NodeId),
        object: ValueId,
        what: &str,
        ty: &HirType,
        copying: bool,
        mut read: impl FnMut(&mut Self, ValueId, OwnKeys) -> Result<ValueId, Diagnostic>,
    ) -> Result<ValueId, Diagnostic> {
        let own = self.own_keys_for(id, argument, object, copying)?;
        let others = self.held_with_other_keys(id, object, &own, copying)?;
        if others.is_empty() {
            return read(self, object, own);
        }
        let origin = self.origin(id);
        let join = self.new_block();
        let erased = self.erased(object, Absent::Impossible, &origin);
        for (owner, keys) in others {
            let (classes, test) = self.keys_test(owner);
            let is = self.push(
                OpKind::InstanceOf {
                    value: erased,
                    classes,
                    test,
                },
                HirType::Bool,
                origin.clone(),
            );
            let (arm, next) = (self.new_block(), self.new_block());
            self.terminate(Terminator::Branch {
                cond: is,
                then_target: arm,
                then_args: Vec::new(),
                else_target: next,
                else_args: Vec::new(),
            });
            self.switch_to(arm);
            let made = keys.and_then(|own| {
                let held = self.push(
                    OpKind::unerase(erased),
                    HirType::Managed(ManagedType::Object(owner)),
                    origin.clone(),
                );
                read(self, held, own)
            });
            match made {
                Ok(made) => self.terminate(Terminator::Jump {
                    target: join,
                    args: vec![made],
                }),
                Err(why) => {
                    let held = super::describe(self.snapshot, owner);
                    self.stop_by_name(&format!("{what} of {held}: {}", why.message), &origin);
                }
            }
            self.switch_to(next);
        }
        let made = read(self, object, own)?;
        self.terminate(Terminator::Jump {
            target: join,
            args: vec![made],
        });
        let answer = self.push_block_param(join, ty.clone(), origin);
        self.switch_to(join);
        Ok(answer)
    }

    /// The types an object held as `own.owner` may be laid out as whose own
    /// keys are not `own`'s, each with its keys or why they cannot be listed.
    /// A class is before the class it extends: the JVM's test of a class passes
    /// a subclass's object.
    ///
    /// By name and order alone. An object with the same keys keeps their
    /// presence bits from its allocation, so `own` reads it too.
    fn held_with_other_keys(
        &mut self,
        id: NodeId,
        object: ValueId,
        own: &OwnKeys,
        copying: bool,
    ) -> Result<Vec<HeldAs>, Diagnostic> {
        if self.known_allocation(object).is_some() {
            return Ok(Vec::new());
        }
        let mut found: Vec<HeldAs> = Vec::new();
        for owner in self.held_as(own.owner) {
            // One whose layout is refused is never built.
            let Ok(layout) = self.layout_of(id, owner) else {
                continue;
            };
            let names = self
                .keys_of_an_error(owner, &layout, self.enumerable_fields(owner, &layout))
                .map_or_else(
                    |_| Vec::new(),
                    |fields| {
                        property_order(fields.iter().map(|(_, name)| name.as_str()))
                            .into_iter()
                            .map(|(_, name)| name)
                            .collect()
                    },
                );
            let same_shape = own
                .layout
                .same_shape(&layout.fields, &layout.methods, layout.base);
            let symbols = |key: &PropertyKey| matches!(key, PropertyKey::Symbol(_));
            if names.iter().eq(own.keys.iter().map(|key| &key.name))
                && (!copying
                    || (same_shape
                        && self.enumerable_members(owner, &layout, symbols)
                            == self.enumerable_members(own.owner, &own.layout, symbols)))
            {
                continue;
            }
            // One layout is one descriptor, but for a class of errors.
            if !self.hierarchy.is_an_error(owner) && same_shape {
                return Err(self.unsupported(
                    id,
                    &format!(
                        "the own keys of objects of two types laid out alike that have different \
                         ones ({} and {})",
                        super::describe(self.snapshot, own.owner),
                        super::describe(self.snapshot, owner)
                    ),
                ));
            }
            let lister = (!copying).then(|| self.lister_at(id));
            let keys = self.keys_laid_out(id, None, owner, layout, lister);
            // An error is what a type that names errors holds, and no accident
            // of its structure: one whose keys cannot be listed is refused here.
            let keys = if self.hierarchy.names_an_error(own.owner) {
                Ok(keys?)
            } else {
                keys
            };
            let at = found
                .iter()
                .position(|(earlier, _)| self.hierarchy.descends_from(owner, *earlier))
                .unwrap_or(found.len());
            found.insert(at, (owner, keys));
        }
        self.errors_first(&mut found, |(owner, _)| *owner);
        Ok(found)
    }

    /// The own enumerable keys of `object`, the value of `argument`, as the
    /// type it is held at has them.
    fn own_keys(
        &mut self,
        id: NodeId,
        argument: NodeId,
        object: ValueId,
    ) -> Result<OwnKeys, Diagnostic> {
        self.own_keys_for(id, argument, object, false)
    }

    fn own_keys_for(
        &mut self,
        id: NodeId,
        argument: NodeId,
        object: ValueId,
        copying: bool,
    ) -> Result<OwnKeys, Diagnostic> {
        let (owner, layout) = self.own_layout(id, argument, object, copying)?;
        if copying
            && self
                .snapshot
                .types
                .get(owner.0 as usize)
                .is_some_and(|record| {
                    matches!(record.kind, TypeKind::Tuple(_) | TypeKind::Function(_))
                })
        {
            return Err(self.unsupported(
                id,
                "object rest from a tuple or function layout without an own-key plan",
            ));
        }
        if copying
            && (self
                .known_allocation(object)
                .is_some_and(crate::hir::is_json_record)
                || (self.known_allocation(object).is_none()
                    && !self.json_record_owners(owner).is_empty()))
        {
            return Err(self.unsupported(
                id,
                "object rest from a parsed object with a run-time own-key order",
            ));
        }
        let lister = (!copying).then(|| self.lister_at(id));
        self.keys_laid_out(id, Some(argument), owner, layout, lister)
    }

    /// Inspection reads the ordered keys of the exact layout it dispatches to.
    pub(super) fn keys_to_inspect(
        &mut self,
        id: NodeId,
        owner: TypeId,
    ) -> Result<OwnKeys, Diagnostic> {
        let layout = self.layout_of(id, owner)?;
        self.keys_laid_out(id, None, owner, layout, Some(Lister::Keys))
    }

    /// The own enumerable keys of an object laid out as `owner`, in the order
    /// JavaScript lists them.
    fn keys_laid_out(
        &mut self,
        id: NodeId,
        argument: Option<NodeId>,
        owner: TypeId,
        layout: Layout,
        lister: Option<Lister>,
    ) -> Result<OwnKeys, Diagnostic> {
        if let Some(lister) = lister {
            self.copies_list_their_keys(id, owner, &layout, lister)
                .map_err(|why| {
                    self.unsupported(id, &format!("an `Object` static or `for...in` over {why}"))
                })?;
        }
        let enumerable = self.enumerable_fields(owner, &layout);
        let enumerable = self
            .keys_of_an_error(owner, &layout, enumerable)
            .map_err(|why| {
                self.unsupported(id, &format!("an `Object` static or `for...in` over {why}"))
            })?;
        let enumerable = match argument {
            Some(argument) => self.as_that_literal_writes_them(argument, enumerable),
            None => enumerable,
        };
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
                    Some(self.enumerated_bit(id, owner, &PropertyKey::Name(name.clone()))?)
                } else {
                    None
                };
            keys.push(OwnKey {
                from: enumerable[at].0,
                name,
                bit,
            });
        }
        Ok(OwnKeys {
            owner,
            layout,
            keys,
        })
    }

    /// The presence bit of the optional property `name`, which every write of
    /// it keeps.
    pub(super) fn enumerated_bit(
        &self,
        id: NodeId,
        owner: TypeId,
        name: &PropertyKey,
    ) -> Result<u32, Diagnostic> {
        use crate::hir::presence::{BITS, Presence};
        let asked = match name.public_name() {
            Some(name) => self.presence_keys.contains(name),
            None => self.keeps_presence(name),
        };
        if !asked {
            return Err(self.unsupported(
                id,
                &format!(
                    "an enumeration of the optional property `{name}` of a type argument, whose \
                     presence nothing records"
                ),
            ));
        }
        match self.presence_of_key(owner, name) {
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
        let present = self.own_key_presence(object, &keys, origin);
        let length = self.count_present_keys(&present, origin);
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

    pub(super) fn own_key_presence(
        &mut self,
        object: ValueId,
        keys: &[OwnKey],
        origin: &Origin,
    ) -> Vec<Option<ValueId>> {
        keys.iter()
            .map(|key| key.bit.map(|bit| self.has_bit(object, bit, origin)))
            .collect()
    }

    pub(super) fn count_present_keys(
        &mut self,
        present: &[Option<ValueId>],
        origin: &Origin,
    ) -> ValueId {
        let always = present.iter().filter(|held| held.is_none()).count();
        let mut length = self.count_constant(always, origin);
        for held in present.iter().flatten() {
            length = self.one_more_if(length, *held, origin);
        }
        length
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
            if !last
                && self.added_keys.deleted.contains(name)
                && (self.added_keys.layout_deleted.contains(name)
                    || self.json_record_owners(object).is_empty())
            {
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
            if self.added_keys.assigned.contains(name)
                && (self.added_keys.layout_assigned.contains(name)
                    || self.json_record_owners(object).is_empty())
            {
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
