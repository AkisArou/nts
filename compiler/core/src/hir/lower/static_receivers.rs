//! The class a static member runs with.
//!
//! `B.m()` runs `A`'s `m` with `this` being `B`: `this.x` reads `B`'s `x`,
//! `this.n()` calls `B`'s `n`, `new this()` builds a `B`. The receiver is known
//! at almost every such site, so nothing is looked up at run time there: this
//! pass writes the answer into the snapshot before anything is lowered.
//!
//! - **A copy per receiving class**, where the member can tell the classes
//!   apart ([`analysis`]). `A`'s `m` is copied under `B` as `B.m@A`, an ordinary
//!   static member of `B`, and the call names the copy. A member that never
//!   uses its receiver, or whose uses all answer the same through both classes,
//!   keeps its one body, and the call is left as it was.
//! - **A test per class** where the receiver is a value that may be several
//!   classes (`T: typeof A`) and the member answers differently through them:
//!   `T === B ? B.m() : A.m()`, over the classes the program uses as values.
//! - **A slot of its own** for an inherited static field a write reaches
//!   through a subclass. The write makes the subclass's own property, and a
//!   read finds it or, until then, the base's ([`InheritedSlot`]).
//!
//! Everything after this pass sees ordinary members, calls and slots, so
//! closures, generators, raising copies and initialization need no case for a
//! receiver. A program with no such site is not copied and not changed.

mod analysis;
mod candidates;
mod class_object;
mod rewrite;

use nts_semantic_schema::{
    DeclarationModifiers, PropertyKey, SemanticSnapshot, SymbolId, TypeId, syntax,
};
use rustc_hash::{FxHashMap, FxHashSet};

use super::module_bindings::ModuleScope;
use super::{
    Branch, Diagnostic, FuncBuilder, HirType, LoweringSnapshot, NodeId, NodeKind, OpKind, Place,
    ValueId, access,
};

/// What the rewritten snapshot cannot say by itself.
#[derive(Default)]
pub(super) struct StaticReceivers {
    /// Nodes appended by the static rewrite are implementation details.
    source_nodes: Option<usize>,
    /// Static fields that are a class's own only once something defines them.
    slots: Vec<InheritedSlot>,
    /// Sites whose receiver this compiler cannot bind, with the reason.
    refusals: FxHashMap<NodeId, String>,
    /// Expressions reading, writing or calling a private static through a
    /// class that did not declare it, with node's message.
    brand_failures: FxHashMap<NodeId, String>,
    /// Sites bound to an override, whose representation may be narrower than
    /// the one the checker's type gives the site.
    overridden: FxHashSet<NodeId>,
    /// Names standing for the value of a receiver that is evaluated once and
    /// compared with several classes, by the comparison evaluating it.
    shared: FxHashMap<NodeId, Vec<NodeId>>,
    /// Receivers whose site then names a class: evaluated where the site is,
    /// and asked to be there as any member's receiver is.
    receivers: FxHashMap<NodeId, Asked>,
    /// Members written through a class held in a value, by the receiver whose
    /// presence the read or the store there asks for.
    places: FxHashMap<NodeId, NodeId>,
}

/// What a site asks of the class before its dot, naming the member for node's
/// message where there is none.
#[derive(Clone)]
enum Asked {
    /// To be there, before anything after it runs.
    Now(String),
    /// To be there when its place is read or stored to, which is after the
    /// value of a plain `=`.
    AtThePlace(String),
    /// Nothing: a `?.` compares it with `null` next.
    Nothing,
}

/// A static field `own` that reads as `base` until its class defines it: by a
/// write through a class that only inherits the field, or by the class's own
/// field definition where code can run before it.
struct InheritedSlot {
    class: NodeId,
    key: PropertyKey,
    own: SymbolId,
    base: SymbolId,
    /// The field declaration defining `own`, where the class has one.
    definition: Option<NodeId>,
}

/// The base slot a global stands in for until its flag is set.
#[derive(Clone, Copy, Debug)]
pub(super) struct Inherited {
    pub(super) flag: u32,
    pub(super) base: u32,
}

impl StaticReceivers {
    pub(super) fn is_empty(&self) -> bool {
        self.slots.is_empty()
            && self.refusals.is_empty()
            && self.brand_failures.is_empty()
            && self.overridden.is_empty()
            && self.shared.is_empty()
            && self.receivers.is_empty()
            && self.places.is_empty()
    }

    /// Whether evaluating `at` throws because its receiver lacks the brand.
    pub(super) fn fails_a_brand_check(&self, at: NodeId) -> bool {
        self.brand_failures.contains_key(&at)
    }

    /// Whether `field` is defined at its place in the class body even where
    /// its value is a constant, because code before it reads the base's.
    pub(super) fn defines_in_place(&self, field: NodeId) -> bool {
        self.slots.iter().any(|slot| slot.definition == Some(field))
    }

    /// A write can add an inherited field to this class's own key order.
    pub(super) fn adds_inherited_field(&self, class: NodeId) -> bool {
        self.slots
            .iter()
            .any(|slot| slot.class == class && slot.definition.is_none())
    }
}

/// Bind every static receiver the program determines. `None` where every site
/// already names what it runs.
pub(super) fn bind(snapshot: &SemanticSnapshot) -> Option<(SemanticSnapshot, StaticReceivers)> {
    let has_statics = snapshot.nodes.iter().any(|node| {
        node.modifiers.contains(DeclarationModifiers::STATIC)
            && matches!(
                node.kind,
                NodeKind::Syntax(
                    syntax::METHOD_DECLARATION
                        | syntax::GET_ACCESSOR
                        | syntax::SET_ACCESSOR
                        | syntax::PROPERTY_DECLARATION
                )
            )
    });
    if !has_statics {
        return None;
    }
    let indexed = LoweringSnapshot::new(snapshot);
    let probe = FuncBuilder::probe(&indexed);
    let analysis = analysis::Analysis::new(&probe)?;
    rewrite::apply(snapshot, &analysis)
}

/// Storage for the slots [`bind`] found, after the declared static fields have
/// theirs.
pub(super) fn collect_slots(snapshot: &LoweringSnapshot<'_>, scope: &mut ModuleScope) {
    for slot in &snapshot.static_receivers.slots {
        let name = snapshot.symbols[slot.own.0 as usize]
            .name
            .public_name()
            .unwrap_or("static")
            .to_owned();
        let Some(&base) = scope.variables.get(&slot.base.0) else {
            if let Some(reason) = scope.unsupported.get(&slot.base.0).cloned() {
                scope.unsupported.insert(slot.own.0, reason);
            }
            continue;
        };
        let origin = scope.globals[base as usize].origin.clone();
        let own = if let Some(&own) = scope.variables.get(&slot.own.0) {
            own
        } else if slot.definition.is_some() {
            continue;
        } else {
            let own = scope.add_static_slot(&name, scope.types[base as usize].clone(), &origin);
            scope.variables.insert(slot.own.0, own);
            own
        };
        let flag = scope.add_static_slot(&format!("{name}#own"), HirType::Bool, &origin);
        scope.inherited.insert(own, Inherited { flag, base });
    }
}

impl FuncBuilder<'_> {
    /// Whether the site at `id` runs an override of what the checker named.
    pub(super) fn binds_an_override(&self, id: NodeId) -> bool {
        self.snapshot.static_receivers.overridden.contains(&id)
    }

    /// What the plan says `id` is instead of what is written there.
    pub(super) fn lower_static_receiver(
        &mut self,
        id: NodeId,
    ) -> Option<Result<ValueId, Diagnostic>> {
        if self.snapshot.static_receivers.is_empty() {
            return None;
        }
        if let Err(refused) = self.check_static_receiver(id) {
            return Some(Err(refused));
        }
        if let Some(&value) = self.shared_receivers.get(&id) {
            return Some(Ok(value));
        }
        if self.class_receiver != Some(id)
            && let Some(asked) = self.snapshot.static_receivers.receivers.get(&id)
        {
            return Some(self.lower_class_receiver(id, asked));
        }
        self.lower_static_brand_failure(id)
    }

    /// The value before the dot of a site that names the classes it may be.
    fn lower_class_receiver(&mut self, id: NodeId, asked: &Asked) -> Result<ValueId, Diagnostic> {
        // Which class it is, and whether it is one, is a guard's question, and
        // is asked of the value as it is held: read back at the type written
        // for it, it would need a layout its class need not have.
        let held = self.through_assertions(id);
        let tested = self.tested.replace(held);
        // The access asks for the value in its turn.
        let outer = self.class_receiver.replace(held);
        let received = access::receiver(self, held);
        self.class_receiver = outer;
        self.tested = tested;
        let (value, guard) = received?;
        self.class_guards.remove(&id);
        if let Some(guard) = guard {
            match asked {
                Asked::Now(member) => {
                    let key = access::Key::Name(member.clone());
                    access::require(self, id, &guard, &key, false)?;
                }
                Asked::AtThePlace(member) => {
                    self.class_guards
                        .insert(id, (guard, access::Key::Name(member.clone())));
                }
                Asked::Nothing => {}
            }
        }
        if let Some(names) = self.snapshot.static_receivers.shared.get(&id) {
            self.shared_receivers
                .extend(names.iter().map(|&name| (name, value)));
        }
        Ok(value)
    }

    /// Where a member of a class held in a value is written. The class before
    /// the dot is evaluated first, once, and asked to be there by the first
    /// read or store at the place.
    pub(super) fn class_place(&mut self, target: NodeId) -> Option<Result<Place, Diagnostic>> {
        let &receiver = self.snapshot.static_receivers.places.get(&target)?;
        Some((|| {
            // The last of several arms names its class, and the test before it
            // evaluated the receiver.
            let here = self.children(target).first() == Some(&receiver);
            if here {
                let value = self.lower_expression(receiver)?;
                self.shared_receivers.insert(receiver, value);
            }
            let place = self.written_place(target);
            if here {
                self.shared_receivers.remove(&receiver);
            }
            let (guard, key) = match self.class_guards.get(&receiver).cloned() {
                Some((guard, key)) => (Some(guard), key),
                None => return place,
            };
            Ok(access::protect(place?, guard, key))
        })())
    }

    /// Whether `at` is a class before the dot whose absence throws.
    pub(super) fn asks_an_absent_class(&self, at: NodeId) -> bool {
        self.snapshot
            .static_receivers
            .receivers
            .get(&at)
            .is_some_and(|asked| !matches!(asked, Asked::Nothing))
            && access::nullable(self, at)
    }

    pub(super) fn check_static_receiver(&self, id: NodeId) -> Result<(), Diagnostic> {
        match self.snapshot.static_receivers.refusals.get(&id) {
            Some(reason) => Err(self.unsupported(id, reason)),
            None => Ok(()),
        }
    }

    /// A private static reached through a class that did not declare it: node's
    /// `TypeError`, after the value a plain assignment evaluates first.
    fn lower_static_brand_failure(&mut self, id: NodeId) -> Option<Result<ValueId, Diagnostic>> {
        let message = self.snapshot.static_receivers.brand_failures.get(&id)?;
        Some((|| {
            if self.kind_of(id) == Some(syntax::BINARY_EXPRESSION)
                && let [_, operator, value] = self.children(id)[..]
                && self.kind_of(operator) == Some(syntax::EQUALS_TOKEN)
            {
                self.lower_for_its_effects(value)?;
            }
            let origin = self.origin(id);
            let always = self.push(OpKind::ConstBool(true), HirType::Bool, origin.clone());
            self.refuse_when(id, always, "TypeError", message)?;
            let ty = self.call_result_type(id).unwrap_or(HirType::Void);
            Ok(self.push(OpKind::ConstUndefined, ty, origin))
        })())
    }

    /// The value a static field's slot reads as: its own, or its base's until
    /// the class has one of its own.
    pub(super) fn read_static_slot(
        &mut self,
        id: NodeId,
        global: u32,
    ) -> Result<ValueId, Diagnostic> {
        let ty = self.module.types[global as usize].clone();
        let origin = self.origin(id);
        let own = self.push(OpKind::GlobalGet(global), ty.clone(), origin.clone());
        let Some(inherited) = self.module.inherited.get(&global).copied() else {
            return Ok(own);
        };
        let base = self.read_static_slot(id, inherited.base)?;
        let base = self.coerce_from(base, &ty, id, id)?;
        let defined = self.push(OpKind::GlobalGet(inherited.flag), HirType::Bool, origin);
        self.lower_branching_value_at(id, ty, defined, Branch::Value(own), Branch::Value(base))
    }

    /// A store to a field its class did not have ends the base's answering
    /// for it.
    pub(super) fn mark_static_slot_defined(&mut self, id: NodeId, global: u32) {
        let Some(inherited) = self.module.inherited.get(&global).copied() else {
            return;
        };
        let origin = self.origin(id);
        let defined = self.push(OpKind::ConstBool(true), HirType::Bool, origin.clone());
        self.push(
            OpKind::GlobalSet {
                global: inherited.flag,
                value: defined,
            },
            HirType::Void,
            origin,
        );
    }

    /// What the override a call is bound to hands back, where its own
    /// signature says. A generic one's result is the call's.
    pub(super) fn override_result(&self, call: NodeId) -> Option<HirType> {
        let target = self.snapshot.call_targets.get(&call)?;
        let signature = &self.snapshot.signatures[target.signature.0 as usize];
        if !signature.type_parameters.is_empty() {
            return None;
        }
        self.represent_result(signature.return_type)
    }

    /// The value of a site bound to an override, as the site's type holds it.
    pub(super) fn take_override(
        &mut self,
        id: NodeId,
        value: ValueId,
        source: NodeId,
    ) -> Result<ValueId, Diagnostic> {
        let Some(want) = self.call_result_type(id) else {
            return Ok(value);
        };
        if self.values[value.0 as usize].ty == want {
            return Ok(value);
        }
        self.coerce_from(value, &want, id, source)
    }
}

/// The types of `class` itself, `typeof C`, whose construct signature makes
/// its instances.
fn constructor_type(probe: &FuncBuilder<'_>, class: NodeId) -> Option<TypeId> {
    let snapshot = probe.snapshot;
    let instance = super::instance_type_of(snapshot, class)?;
    let symbol = super::class_symbol(snapshot, instance)?;
    snapshot
        .types
        .iter()
        .position(|record| {
            record.symbol == Some(SymbolId(symbol))
                && matches!(record.kind, super::TypeKind::Function(signature)
                    if snapshot.signatures[signature.0 as usize].return_type == instance)
        })
        .and_then(|at| u32::try_from(at).ok())
        .map(TypeId)
}
