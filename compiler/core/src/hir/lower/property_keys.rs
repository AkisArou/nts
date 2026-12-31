//! Resolve property keys and lower string record key operations.
//!
//! String record keys are distinct from a Map's `SameValueZero` keys.
//! Capture a reference's raw key once, but convert at each read and write:
//! `GetValue` and `PutValue` each apply `ToPropertyKey`. This keeps a simple store's
//! conversion after its RHS and leaves compound/update conversions separate.

use nts_semantic_schema::{SymbolId, walk};

use super::snapshot_queries::binding_is_immutable;
use super::{
    Absent, BinOp, CONSTRUCTOR_KEY, Diagnostic, FuncBuilder, HirType, LiteralValue, ManagedType,
    NodeId, OpKind, PropertyKey, SemanticSnapshot, Terminator, TypeId, TypeKind, ValueId,
    is_a_generic_declaration, syntax,
};
use crate::hir::tags;

/// The member name carried by a checked string or number literal type.
pub(super) fn constant_member_name(snapshot: &SemanticSnapshot, node: NodeId) -> Option<String> {
    match &snapshot
        .types
        .get(snapshot.node_types.get(&node)?.0 as usize)?
        .kind
    {
        TypeKind::Literal(LiteralValue::String(text)) => text.as_utf8().map(str::to_owned),
        TypeKind::Literal(LiteralValue::Number(value)) => Some(crate::number::to_js_string(*value)),
        #[expect(
            clippy::match_same_arms,
            reason = "keep audited semantic type variants explicit"
        )]
        TypeKind::NonPrimitive | TypeKind::UniqueSymbol => None,
        _ => None,
    }
}

fn numeric_member_name(snapshot: &SemanticSnapshot, name: NodeId) -> Option<String> {
    walk::text_of(snapshot, name)
        .and_then(crate::number::parse_literal)
        .map(crate::number::to_js_string)
        .or_else(|| constant_member_name(snapshot, name))
}

/// The actual literal key on normal completion, following const initializers.
/// Lowering can additionally require that skipping the read preserves effects.
pub(super) fn proven_member_name(
    snapshot: &SemanticSnapshot,
    mut at: NodeId,
    can_read: impl Fn(NodeId, SymbolId) -> bool,
) -> Option<String> {
    let mut visited = rustc_hash::FxHashSet::default();
    loop {
        at = walk::through_value_wrappers(snapshot, at)?;
        let node = snapshot.nodes.get(at.0 as usize)?;
        match walk::kind_of(snapshot, at)? {
            kind @ (syntax::STRING_LITERAL | syntax::NO_SUBSTITUTION_TEMPLATE_LITERAL) => {
                return walk::text_of(snapshot, at)
                    .or_else(|| {
                        let symbol = snapshot.symbols.get(node.symbol?.0 as usize)?;
                        (kind == syntax::STRING_LITERAL)
                            .then(|| symbol.name.public_name())
                            .flatten()
                    })
                    .map(str::to_owned)
                    .or_else(|| constant_member_name(snapshot, at));
            }
            syntax::NUMERIC_LITERAL => return numeric_member_name(snapshot, at),
            syntax::IDENTIFIER => {}
            _ => return None,
        }
        if snapshot.ambient_values.contains_key(&at) {
            return None;
        }
        let symbol = walk::denoted(snapshot, node.symbol?);
        let binding = snapshot.symbols.get(symbol.0 as usize)?;
        let [declaration] = binding.declarations.as_slice() else {
            return None;
        };
        if !visited.insert(symbol)
            || binding.aliased.is_some()
            || !can_read(at, symbol)
            || walk::kind_of(snapshot, *declaration) != Some(syntax::VARIABLE_DECLARATION)
            || !binding_is_immutable(snapshot, symbol)
        {
            return None;
        }
        at = walk::child(snapshot, *declaration, "initializer")?;
    }
}

pub(super) const OBJECT_PROTOTYPE_MEMBERS: &[&str] = &[
    "constructor",
    "hasOwnProperty",
    "isPrototypeOf",
    "propertyIsEnumerable",
    "toLocaleString",
    "toString",
    "valueOf",
    "__proto__",
    "__defineGetter__",
    "__defineSetter__",
    "__lookupGetter__",
    "__lookupSetter__",
];

const I32: HirType = HirType::Int {
    bits: 32,
    signed: true,
};

#[derive(Clone, Copy)]
pub(super) enum Action {
    Get,
    Set(ValueId),
    Has,
    In,
    Delete,
}

impl Action {
    const fn helper(self) -> &'static str {
        match self {
            Self::Get => "nts_map_get",
            Self::Set(_) => "nts_map_set",
            Self::Has | Self::In => "nts_map_has",
            Self::Delete => "nts_map_delete",
        }
    }

    const fn result(self) -> HirType {
        match self {
            Self::Get | Self::Set(_) => HirType::Erased,
            Self::Has | Self::In | Self::Delete => HirType::Bool,
        }
    }
}

pub(super) fn string_record(builder: &FuncBuilder<'_>, table: ValueId) -> bool {
    string_record_type(&builder.values[table.0 as usize].ty)
}

pub(super) fn string_record_type(ty: &HirType) -> bool {
    matches!(ty,
        HirType::Managed(ManagedType::Table(key, _))
        if **key == HirType::Managed(ManagedType::String))
}

/// Erasure captures the key's value, including which absence a null string
/// pointer means. It performs no property-key conversion and runs no code.
pub(super) fn capture(
    builder: &mut FuncBuilder<'_>,
    source: NodeId,
    key: ValueId,
) -> Result<ValueId, Diagnostic> {
    builder.coerce(key, &HirType::Erased, source)
}

/// A computed literal normalizes its key before it evaluates the initializer.
/// The string table has no storage for a symbol property.
pub(super) fn literal_string_key(
    builder: &mut FuncBuilder<'_>,
    site: NodeId,
    source: NodeId,
    value: ValueId,
) -> Result<ValueId, Diagnostic> {
    let value = builder.convert_to_primitive(
        site,
        source,
        value,
        super::primitive_conversion::PrimitiveHint::String,
    )?;
    let reason =
        "a symbol property stored in a string-keyed record, which this runtime does not hold";
    match builder.values[value.0 as usize].ty {
        HirType::Managed(ManagedType::Symbol) => return Err(builder.unsupported(source, reason)),
        HirType::Erased => {
            let tag = builder.primitive_tag(site, value);
            let symbol = is_tag(builder, site, tag, tags::SYMBOL);
            builder.stop_when(site, symbol, reason);
        }
        _ => {}
    }
    let text = builder.as_string(source, value)?;
    Ok(builder.erased(text, Absent::Impossible, &builder.origin(site)))
}

fn already_string(builder: &FuncBuilder<'_>, key: ValueId) -> bool {
    let OpKind::Erase {
        value,
        absent: Absent::Impossible,
        ..
    } = builder.values[key.0 as usize].kind
    else {
        return false;
    };
    builder.values[value.0 as usize].ty == HirType::Managed(ManagedType::String)
}

/// The string-tagged fast path goes directly to the table operation. Neither
/// a symbol nor an object is ever handed to the string-specialized hash.
pub(super) fn apply(
    builder: &mut FuncBuilder<'_>,
    at: NodeId,
    table: ValueId,
    key: ValueId,
    action: Action,
) -> Result<ValueId, Diagnostic> {
    if !string_record(builder, table) || already_string(builder, key) {
        return Ok(operate(builder, at, table, key, action));
    }
    by_property_key(
        builder,
        at,
        key,
        action.result(),
        |builder, key| Ok(operate(builder, at, table, key, action)),
        |builder| Ok(symbol_result(builder, at, action)),
    )
}

/// What a tagged key is once it is a property key: `on_string` answers for a
/// string, still tagged, and `on_symbol` for a symbol, or stops.
pub(super) fn by_property_key<'a>(
    builder: &mut FuncBuilder<'a>,
    at: NodeId,
    key: ValueId,
    result: HirType,
    on_string: impl FnOnce(&mut FuncBuilder<'a>, ValueId) -> Result<ValueId, Diagnostic>,
    on_symbol: impl FnOnce(&mut FuncBuilder<'a>) -> Result<Option<ValueId>, Diagnostic>,
) -> Result<ValueId, Diagnostic> {
    let origin = builder.origin(at);
    let tag = builder.push(OpKind::TagOf { value: key }, I32, origin.clone());
    let string = builder.new_block();
    let string_key = builder.push_block_param(string, HirType::Erased, origin.clone());
    let cold = builder.new_block();
    let is_string = is_tag(builder, at, tag, tags::STRING);
    builder.terminate(Terminator::Branch {
        cond: is_string,
        then_target: string,
        then_args: vec![key],
        else_target: cold,
        else_args: Vec::new(),
    });
    builder.switch_to(cold);
    let symbol = builder.new_block();
    let primitive = builder.new_block();
    let is_symbol = is_tag(builder, at, tag, tags::SYMBOL);
    builder.terminate(Terminator::Branch {
        cond: is_symbol,
        then_target: symbol,
        then_args: Vec::new(),
        else_target: primitive,
        else_args: Vec::new(),
    });
    builder.switch_to(primitive);
    let format = builder.new_block();
    let primitive_key = builder.push_block_param(format, HirType::Erased, origin.clone());
    for allowed in [
        tags::NUMBER,
        tags::BOOLEAN,
        tags::NULL,
        tags::UNDEFINED,
        tags::BIGINT,
    ] {
        let next = builder.new_block();
        let matches = is_tag(builder, at, tag, allowed);
        builder.terminate(Terminator::Branch {
            cond: matches,
            then_target: format,
            then_args: vec![key],
            else_target: next,
            else_args: Vec::new(),
        });
        builder.switch_to(next);
    }
    let converted = convert_object_key(builder, at, key)?;
    let converted = builder.coerce(converted, &HirType::Erased, at)?;
    let tag = builder.primitive_tag(at, converted);
    let is_symbol = is_tag(builder, at, tag, tags::SYMBOL);
    builder.terminate(Terminator::Branch {
        cond: is_symbol,
        then_target: symbol,
        then_args: Vec::new(),
        else_target: format,
        else_args: vec![converted],
    });
    builder.switch_to(format);
    let text = builder.runtime_call(
        "nts_value_to_string",
        vec![primitive_key],
        HirType::Managed(ManagedType::String),
        origin.clone(),
    );
    // `ToString`'s answer is a string, never absent.
    let formatted = builder.erased(text, Absent::Impossible, &origin);
    builder.terminate(Terminator::Jump {
        target: string,
        args: vec![formatted],
    });

    let merge = builder.new_block();
    let result = builder.push_block_param(merge, result, origin);
    builder.switch_to(string);
    let found = on_string(builder, string_key)?;
    builder.terminate(Terminator::Jump {
        target: merge,
        args: vec![found],
    });
    builder.switch_to(symbol);
    if let Some(missing) = on_symbol(builder)? {
        builder.terminate(Terminator::Jump {
            target: merge,
            args: vec![missing],
        });
    }
    builder.switch_to(merge);
    Ok(result)
}

fn convert_object_key(
    builder: &mut FuncBuilder<'_>,
    at: NodeId,
    key: ValueId,
) -> Result<ValueId, Diagnostic> {
    if let OpKind::Erase {
        value,
        absent: Absent::Impossible,
        ..
    } = builder.values[key.0 as usize].kind
        && builder.may_be_object(at, value)
    {
        builder.convert_to_primitive(
            at,
            at,
            value,
            super::primitive_conversion::PrimitiveHint::String,
        )
    } else {
        builder.descriptor_to_primitive(
            at,
            at,
            key,
            super::primitive_conversion::PrimitiveHint::String,
        )
    }
}

fn is_tag(builder: &mut FuncBuilder<'_>, at: NodeId, tag: ValueId, expected: u32) -> ValueId {
    let origin = builder.origin(at);
    let expected = builder.push(OpKind::ConstInt(i128::from(expected)), I32, origin.clone());
    builder.push(
        OpKind::Binary {
            op: BinOp::Eq,
            lhs: tag,
            rhs: expected,
        },
        HirType::Bool,
        origin,
    )
}

fn operate(
    builder: &mut FuncBuilder<'_>,
    at: NodeId,
    table: ValueId,
    key: ValueId,
    action: Action,
) -> ValueId {
    let origin = builder.origin(at);
    let mut args = vec![table, key];
    let returns = match action {
        Action::Set(value) => {
            args.push(value);
            HirType::Void
        }
        _ => action.result(),
    };
    let table_ty = builder.values[table.0 as usize].ty.clone();
    let call = builder.keyed_call(action.helper(), &table_ty, args, returns, origin.clone());
    match action {
        Action::Set(_) => builder.push(OpKind::ConstUndefined, HirType::Erased, origin),
        // Ordinary property deletion succeeds even if the property was absent.
        Action::Delete => builder.push(OpKind::ConstBool(true), HirType::Bool, origin),
        Action::In => inherited_membership(builder, at, key, call),
        _ => call,
    }
}

fn symbol_result(builder: &mut FuncBuilder<'_>, at: NodeId, action: Action) -> Option<ValueId> {
    let kind = match action {
        // This is the same erased absence nts_map_get returns for a missing
        // string key. Its consumer applies the existing result narrowing.
        Action::Get => OpKind::ConstUndefined,
        Action::Has | Action::In => OpKind::ConstBool(false),
        Action::Delete => OpKind::ConstBool(true),
        Action::Set(_) => {
            refuse(
                builder,
                at,
                "a symbol property stored in a string-keyed record, which this runtime does not hold",
            );
            return None;
        }
    };
    Some(builder.push(kind, action.result(), builder.origin(at)))
}

fn refuse(builder: &mut FuncBuilder<'_>, at: NodeId, reason: &str) {
    let origin = builder.origin(at);
    let text = builder.push(
        OpKind::ConstString(reason.to_owned().into()),
        HirType::Managed(ManagedType::String),
        origin.clone(),
    );
    builder.runtime_call("nts_refused", vec![text], HirType::Void, origin);
    builder.terminate(Terminator::Unreachable);
}

/// A record stores own properties. A computed `in` must not answer false for
/// an inherited Object.prototype name just because the table has no entry.
/// Its prototype is not represented, so that uncommon missing-key case stops
/// by name; the existing literal-key proof stays in `lower_in`.
fn inherited_membership(
    builder: &mut FuncBuilder<'_>,
    at: NodeId,
    key: ValueId,
    present: ValueId,
) -> ValueId {
    let origin = builder.origin(at);
    let found = builder.new_block();
    let missing = builder.new_block();
    let merge = builder.new_block();
    let result = builder.push_block_param(merge, HirType::Bool, origin.clone());
    builder.terminate(Terminator::Branch {
        cond: present,
        then_target: found,
        then_args: Vec::new(),
        else_target: missing,
        else_args: Vec::new(),
    });
    builder.switch_to(found);
    builder.terminate(Terminator::Jump {
        target: merge,
        args: vec![present],
    });
    builder.switch_to(missing);
    let text = builder.push(
        OpKind::unerase(key),
        HirType::Managed(ManagedType::String),
        origin.clone(),
    );
    let inherited = builder.new_block();
    for name in OBJECT_PROTOTYPE_MEMBERS {
        let next = builder.new_block();
        let name = builder.push(
            OpKind::ConstString((*name).to_owned().into()),
            HirType::Managed(ManagedType::String),
            origin.clone(),
        );
        let matches = builder.push(
            OpKind::Binary {
                op: BinOp::Eq,
                lhs: text,
                rhs: name,
            },
            HirType::Bool,
            origin.clone(),
        );
        builder.terminate(Terminator::Branch {
            cond: matches,
            then_target: inherited,
            then_args: Vec::new(),
            else_target: next,
            else_args: Vec::new(),
        });
        builder.switch_to(next);
    }
    builder.terminate(Terminator::Jump {
        target: merge,
        args: vec![present],
    });
    builder.switch_to(inherited);
    refuse(
        builder,
        at,
        &format!(
            "an inherited record property ({}), whose prototype this runtime does not record",
            OBJECT_PROTOTYPE_MEMBERS.join(", ")
        ),
    );
    builder.switch_to(merge);
    result
}

pub(super) fn delete(
    builder: &mut FuncBuilder<'_>,
    at: NodeId,
    place: &super::Place,
) -> Result<ValueId, Diagnostic> {
    match place {
        super::Place::Checked { place, guard, .. } => {
            super::access::require_delete(builder, at, guard)?;
            delete(builder, at, place)
        }
        super::Place::Entry { table, key } if string_record(builder, *table) => {
            apply(builder, at, *table, *key, Action::Delete)
        }
        _ => Err(builder.unsupported(at, "deleting a property of this record representation")),
    }
}

impl FuncBuilder<'_> {
    /// The object and the member name a member access reads, in **either**
    /// spelling. `o.name` and `o["name"]` name the same member, and three
    /// questions were each asked of the dot form only: which member a name is
    /// refused *for* ([`Self::member_read_from`]), whether a callee is a
    /// `Math`/`Number`/`String` intrinsic ([`Self::intrinsic_of`]), and whether
    /// it is a `console` method ([`Self::console_method`]).
    ///
    /// So `console["error"](e)` reached **none** of the three: it refused as
    /// "`console`, a global with no definition here" where `console.error(e)`
    /// gets the principled refusal naming what printing an unknown would take,
    /// and the bracket form never reached the console lowering at all. One
    /// helper rather than three preambles, so the two spellings cannot drift
    /// apart again -- which they had, in three places, for as long as the
    /// question was asked three times.
    ///
    /// **A string literal only, and the two exclusions are not caution.** An
    /// identifier key is a *variable*: reading `o[k]` as the name `k` puts it in
    /// the same slot as `o["k"]`, which is the collision
    /// [`Self::literal_name`] exists to prevent one property further out. And a
    /// numeric key is an *index* here -- `xs[0]` -- where in a declaration's
    /// computed name it really does name `"0"`; that is why this does not defer
    /// to `literal_name` for every literal kind, and why widening it to numbers
    /// would make `someGlobal[0]` refuse as a member named `0`.
    pub(super) fn member_access(&self, access: NodeId) -> Option<(NodeId, String)> {
        let member = self.member_reference(access)?;
        let name = if member.indexed {
            if self.kind_of(member.key) != Some(syntax::STRING_LITERAL) {
                return None;
            }
            self.literal_name(member.key)?
        } else {
            self.node(member.key)
                .text
                .as_ref()
                .and_then(|text| text.as_utf8())
                .map(str::to_owned)?
        };
        Some((member.receiver, name))
    }

    /// Semantic member access. String-only analyses project this through
    /// `member_access`; dispatch and field identities keep the full key.
    pub(super) fn member_access_key(&self, access: NodeId) -> Option<(NodeId, PropertyKey)> {
        let member = self.member_reference(access)?;
        let key = if member.indexed {
            self.checked_expression_key(member.key)?
        } else {
            self.property_key(member.key)?
        };
        Some((member.receiver, key))
    }

    pub(super) fn member_read_from(&self, id: NodeId) -> Option<String> {
        let parent = self.node(id).parent?;
        let (object, member) = self.member_access(parent)?;
        (object == id).then_some(member)
    }

    /// The name a declaration or a key node spells.
    ///
    /// One function, because a name is asked for in a dozen places that must
    /// agree -- most sharply for a class member, where the name decides both
    /// the function a member is *emitted* as and the table a call site *finds*
    /// it through. Fixing one and not the other produces a method the emitter
    /// names and nothing can reach.
    ///
    /// Three spellings resolve to the same name. `record`, `"record"` and
    /// `["record"]` are one member; the quotes and the brackets are how a
    /// program writes a name the bare grammar will not take. Node's own
    /// `internal/errors` writes `get ["constructor"]()` for exactly that
    /// reason, since `get constructor()` is a type error.
    ///
    /// Only a literal. `[kSymbol]` and `[prefix + n]` are names the program
    /// decides at run time; both want a property map rather than a field, and
    /// reading one as a name would collide two members into a single slot.
    pub(super) fn literal_name(&self, name: NodeId) -> Option<String> {
        // **A numeric literal's text is the authority on its *value*, not on its
        // *name*.** See [`Self::numeric_member_name`], which is the whole of the
        // reason this early return is guarded.
        if self.kind_of(name) == Some(syntax::NUMERIC_LITERAL) {
            return numeric_member_name(self.snapshot, name);
        }
        if let Some(text) = self
            .node(name)
            .text
            .as_ref()
            .and_then(|text| text.as_utf8())
            .map(str::to_owned)
        {
            return Some(text);
        }
        match self.kind_of(name) {
            // The decoder carries no text on a *string* literal. The checker does carry
            // the *symbol* the name binds, and its name is the answer for every
            // spelling -- `"quoted"`, `["bracketed"]` and `[0]` all name a
            // symbol called what they say. That is also the name TypeScript
            // itself does property lookup by, so taking it here means the
            // compiler and the checker cannot disagree about which member a
            // call site meant.
            Some(syntax::STRING_LITERAL | syntax::NUMERIC_LITERAL) => self
                .node(name)
                .symbol
                .and_then(|symbol| self.snapshot.symbols.get(symbol.0 as usize))
                .and_then(|record| record.name.public_name().map(str::to_owned))
                // No symbol: a literal in an index position, where the type is
                // the constant. Read from the same place `lower_string` reads.
                .or_else(|| self.constant_member_name(name)),
            // A *literal* child only, and checked here rather than by
            // recursing: an identifier in brackets is a variable, not a name.
            // Reading `[kTag]` as the name `kTag` would put it in the same slot
            // as `["kTag"]`, which is the collision this whole refusal exists
            // to prevent.
            Some(syntax::COMPUTED_PROPERTY_NAME) => match self.children(name).as_slice() {
                [only]
                    if matches!(
                        self.kind_of(*only),
                        Some(syntax::STRING_LITERAL | syntax::NUMERIC_LITERAL)
                    ) =>
                {
                    self.literal_name(*only)
                }
                // **A `const` whose type *is* the string it holds.**
                // `const k = "step"` is typed `"step"` rather than `string`, so
                // `[k]` names exactly one property and the checker has already
                // said which -- the brackets suggest a decision at run time and
                // there is none, the same observation `symbol_member_name`
                // makes about `[Symbol.iterator]`.
                //
                // Annotating it, `const k: string = "step"`, widens the type and
                // this correctly stops answering: then the name really is
                // decided at run time, and TypeScript itself stops resolving
                // `o[k]` to a single member.
                [only] => self.constant_member_name(*only),
                _ => None,
            },
            _ => None,
        }
    }

    /// The name a node's *type* spells, where the type is a literal.
    ///
    /// One derivation for two callers that each want the same fact: a string or
    /// numeric literal the decoder gave no text to, and a `const` standing in
    /// for one inside `[ ]`.
    /// The name a numeric literal gives a member: ECMAScript's `ToString` of the
    /// value it denotes, which is neither its spelling nor, necessarily, the
    /// checker's number.
    ///
    /// `[0x10]` names `"16"`, and so do `[0b10000]`, `[0o20]`, `[1.6e1]` and
    /// `[16.0]`. Taking the **spelling** -- which `ast.rs` attaches to a numeric
    /// literal deliberately, because the checker's value is not always the literal
    /// -- put `"0x10"` in the layout while every read looked for `"16"`. An
    /// accessor or method lookup then found nothing and **the reading statement
    /// was dropped with no diagnostic**; a class field `[0x10] = "f"` reached a
    /// slot that was not there and **segfaulted**. Eighteen test262 cases, in
    /// every non-decimal spelling.
    ///
    /// **And the checker's number is not the answer either.**
    /// `[0.9999999999999999]` is a key named `"0.9999999999999999"` in
    /// JavaScript -- a distinct double whose shortest round-trip string is itself
    /// -- while the pre-switch tsgo answered `1` for that literal, which is exactly why `ast.rs`
    /// carries the text. So the two sources are each wrong for a different set of
    /// spellings, and the name comes from the *exact* value of what was written.
    ///
    /// So the name is `crate::number::to_js_string` of the **exact** value, and
    /// what is left here is only which source that value comes from:
    ///
    /// - **the text**, parsed by Rust, for any spelling Rust accepts. That is
    ///   exact, and it is what keeps the checker's rounding out of the answer.
    /// - **the checker's number** for a spelling Rust's parser rejects -- `0x10`,
    ///   `0b10000`, `0o20`, digits with `_` separators. Every one of those is an
    ///   integer, so there is no rounding for the checker to have done.
    ///
    /// **Two rules that looked right were each refuted by one value**, which is
    /// why this ended up as the algorithm rather than a test on spellings. "Use
    /// the checker's number" dies on `[0.9999999999999999]`, whose key is
    /// `"0.9999999999999999"` while the pre-switch tsgo answered `1`. "Use the text when it
    /// reprints identically" dies on `[1e-7]`, whose key is `"1e-7"` while Rust's
    /// `Display` gives `0.0000001` -- so that rule would have started refusing a
    /// key that works today. The conformance lane found both against node before
    /// any of it was built.
    pub(super) fn constant_member_name(&self, node: NodeId) -> Option<String> {
        constant_member_name(self.snapshot, node)
    }

    /// An emitted literal, possibly reached through immutable bindings. The
    /// checked singleton used for layout selection says nothing about whether
    /// evaluating its expression can run code or read an erased declaration.
    pub(super) fn proven_member_name(&self, at: NodeId) -> Option<String> {
        proven_member_name(self.snapshot, at, |at, symbol| {
            !self.module.unsupported.contains_key(&symbol.0)
                && !self.initialization.guards(at, symbol.0)
                && !self.initialization.guards_capture(at, symbol.0)
                && self
                    .initialization
                    .uninitialized_local(at, symbol.0)
                    .is_none()
        })
    }

    /// Evaluate a key before using a statically selected slot. A literal proof
    /// can remove the read. Otherwise keep its effects and guard the slot with
    /// the actual key, so an unchecked assertion cannot select another member.
    pub(super) fn lower_selected_public_key(
        &mut self,
        key: NodeId,
        name: &str,
    ) -> Result<Option<ValueId>, Diagnostic> {
        if self.proven_member_name(key).as_deref() == Some(name) {
            return Ok(None);
        }
        let value = self.lower_expression(key)?;
        if !matches!(
            self.values[value.0 as usize].ty,
            HirType::Managed(ManagedType::String) | HirType::Float { .. } | HirType::Int { .. }
        ) {
            return Err(self.unsupported(
                key,
                "a selected property key without a string or number value",
            ));
        }
        let actual = self.as_string(key, value)?;
        let origin = self.origin(key);
        let expected = self.push(
            OpKind::ConstString(name.to_owned().into()),
            HirType::Managed(ManagedType::String),
            origin.clone(),
        );
        let mismatch = self.push(
            OpKind::Binary {
                op: BinOp::Ne,
                lhs: actual,
                rhs: expected,
            },
            HirType::Bool,
            origin,
        );
        self.stop_when(
            key,
            mismatch,
            &format!("a computed key that differs from the selected property `{name}`"),
        );
        Ok(Some(value))
    }

    /// Evaluate the bracket on a direct reference whose receiver is already read.
    pub(super) fn evaluate_selected_member_key(
        &mut self,
        access: NodeId,
    ) -> Result<(), Diagnostic> {
        if let Some(key) = self.computed_member_key(access) {
            if let Some(PropertyKey::Name(name)) = self.checked_expression_key(key) {
                self.lower_selected_public_key(key, &name)?;
            } else {
                self.lower_expression(key)?;
            }
        }
        Ok(())
    }

    pub(super) fn evaluate_property_name(
        &mut self,
        syntax: NodeId,
        property: &PropertyKey,
    ) -> Result<(), Diagnostic> {
        if self.kind_of(syntax) == Some(syntax::COMPUTED_PROPERTY_NAME)
            && let Some(&key) = self.children(syntax).first()
        {
            if let PropertyKey::Name(name) = property {
                self.lower_selected_public_key(key, name)?;
            } else if self.ambient_in_operand(key).is_some() {
                self.lower_expression(key)?;
            }
        }
        Ok(())
    }

    pub(super) fn elidable_property_name(&self, name: NodeId, selected: &str) -> bool {
        self.kind_of(name) != Some(syntax::COMPUTED_PROPERTY_NAME)
            || self
                .children(name)
                .first()
                .is_some_and(|&key| self.proven_member_name(key).as_deref() == Some(selected))
    }

    /// Which child of a declaration is spelling its name.
    ///
    /// A declaration's children are its name, its parameters, its return
    /// annotation and its body, and more than one reader has to tell them
    /// apart. Answering by kind alone is what put `["size"]` in the return
    /// annotation's place, so callers exclude the node this found rather than
    /// the kinds it accepts.
    pub(super) fn name_node(&self, declaration: NodeId) -> Option<NodeId> {
        self.children(declaration).into_iter().find(|child| {
            matches!(
                self.kind_of(*child),
                Some(
                    syntax::IDENTIFIER
                        // `#check` is a name, and a node kind of its own rather
                        // than an identifier spelled oddly -- so leaving it out
                        // meant a private *method* had no name at all. It was
                        // refused as "a member whose name the program
                        // computes", and the members declared after it in the
                        // same class were neither lowered nor refused.
                        | syntax::PRIVATE_IDENTIFIER
                        | syntax::STRING_LITERAL
                        | syntax::NUMERIC_LITERAL
                        | syntax::COMPUTED_PROPERTY_NAME
                )
            )
        })
    }

    /// The name a class member is declared under, from the member itself.
    pub(super) fn member_name(&self, member: NodeId) -> Option<String> {
        self.literal_name(self.name_node(member)?)
    }

    pub(super) fn member_key(&self, member: NodeId) -> Option<PropertyKey> {
        if self.kind_of(member) == Some(syntax::CONSTRUCTOR) {
            return Some(PropertyKey::Name(CONSTRUCTOR_KEY.to_owned()));
        }
        self.property_key(self.name_node(member)?)
    }

    /// One key decision for declarations and accesses. A unique-symbol
    /// expression supplies its semantic `TypeId`; its description never does.
    pub(super) fn property_key(&self, node: NodeId) -> Option<PropertyKey> {
        match self.kind_of(node)? {
            syntax::PRIVATE_IDENTIFIER => Some(PropertyKey::Private(
                self.node(node)
                    .text
                    .as_ref()
                    .and_then(|text| text.as_utf8())
                    .map(str::to_owned)?,
            )),
            syntax::COMPUTED_PROPERTY_NAME => {
                self.checked_expression_key(*self.children(node).first()?)
            }
            _ => self.literal_name(node).map(PropertyKey::Name),
        }
    }

    pub(super) fn checked_expression_key(&self, expression: NodeId) -> Option<PropertyKey> {
        if let Some(selected) = &self.selected
            && selected.key == expression
        {
            return Some(PropertyKey::Name(selected.name.clone()));
        }
        if let Some(ty) = self.snapshot.node_types.get(&expression)
            && matches!(
                self.snapshot.types.get(ty.0 as usize)?.kind,
                TypeKind::UniqueSymbol
            )
        {
            return Some(PropertyKey::Symbol(*ty));
        }
        self.constant_member_name(expression).map(PropertyKey::Name)
    }

    pub(super) fn access_key(&self, at: NodeId, public_fallback: &str) -> Option<PropertyKey> {
        let member = if let Some(site) = self.call_site(at) {
            site.member(self)
        } else {
            self.member_reference(at)
        };
        match member {
            Some(member) if member.indexed => self.checked_expression_key(member.key),
            Some(member) => self.property_key(member.key),
            None => Some(PropertyKey::Name(public_fallback.to_owned())),
        }
    }

    pub(super) fn required_access_key(
        &self,
        at: NodeId,
        public_fallback: &str,
    ) -> Result<PropertyKey, Diagnostic> {
        self.access_key(at, public_fallback)
            .ok_or_else(|| self.unsupported(at, "a member whose key the program computes"))
    }

    /// Resolve a symbol property by its unique-symbol type identity.
    fn symbol_property_key(&self, ty: TypeId, key: TypeId) -> Option<PropertyKey> {
        let TypeKind::Object { properties } = &self.snapshot.types.get(ty.0 as usize)?.kind else {
            return None;
        };
        properties
            .iter()
            .find(|property| property.name == PropertyKey::Symbol(key))
            .map(|property| property.name.clone())
    }

    pub(super) fn well_known_property_key(
        &self,
        ty: TypeId,
        key: nts_semantic_schema::WellKnownSymbol,
    ) -> Option<PropertyKey> {
        self.symbol_property_key(ty, *self.snapshot.well_known_symbols.get(&key)?)
    }

    /// Whether an expression names a property of an object.
    ///
    /// `o.x` and `o["x"]` are one thing said two ways, and their node shapes
    /// already agree: an object beside a name. What separates them is the kind
    /// of the name node, which [`Self::literal_name`] resolves either way.
    ///
    /// The object's type is what keeps `xs[0]` out. An array index is also a
    /// literal in brackets, and it means something else entirely -- so this
    /// asks the checker what the receiver is rather than what the brackets
    /// contain.
    /// The member an index names, when its *type* is a single literal.
    ///
    /// `None` unless this access is an element access and the index's type is a
    /// string or numeric literal -- everything else keeps `literal_name`'s
    /// answer, which is the node's text and is right for every position where
    /// the source writes the name.
    /// The member a *call's* name node names.
    ///
    /// [`Self::literal_name`] is right wherever the source writes the name --
    /// `o.twice`, `o["twice"]` -- and wrong for `o[k]`, where the node's text is
    /// the **variable** and the member is whatever its type says.
    /// [`Self::indexed_member_name`] answers that, and the read path has asked
    /// it since `a-computed-index-is-not-a-member-name`. The call paths asked
    /// `literal_name` alone, so `m[key]()` looked for a method called `key`.
    ///
    /// Through the node's parent because a call path holds the *call*, and the
    /// access whose index this is sits between them.
    pub(super) fn called_member_name(&self, member: NodeId) -> Option<String> {
        if let Some(access) = self.node(member).parent
            && self.kind_of(access) == Some(syntax::ELEMENT_ACCESS_EXPRESSION)
        {
            return self.indexed_member_name(access, member);
        }
        self.literal_name(member)
    }

    pub(super) fn indexed_member_name(&self, id: NodeId, index: NodeId) -> Option<String> {
        if self.kind_of(id) != Some(syntax::ELEMENT_ACCESS_EXPRESSION) {
            return None;
        }
        match self.checked_expression_key(index)? {
            PropertyKey::Name(name) => Some(name),
            // The description is for dispatch diagnostics. The layout uses
            // the semantic symbol identity in `access_key`.
            key @ PropertyKey::Symbol(_) => self
                .literal_name(index)
                .or_else(|| self.name_of_an_assigned_symbol(index, &key)),
            PropertyKey::Private(_) => None,
        }
    }

    /// What to call the key `Symbol.iterator` in `it[Symbol.iterator]`, where `it`
    /// is an object an assignment gives that member. The key is a member itself and
    /// has no name of its own.
    fn name_of_an_assigned_symbol(&self, index: NodeId, key: &PropertyKey) -> Option<String> {
        if self.kind_of(index) != Some(syntax::PROPERTY_ACCESS_EXPRESSION) {
            return None;
        }
        let [holder, name] = *self.children(index).as_slice() else {
            return None;
        };
        let object = *self.children(self.syntactic_parent(index)?).first()?;
        let ty = *self.snapshot.node_types.get(&object)?;
        super::object_layouts::symbol_assigned(self.snapshot, ty, key)?;
        Some(format!(
            "{}.{}",
            self.literal_name(holder)?,
            self.literal_name(name)?
        ))
    }

    /// Whether an index expression denotes exactly one member name.
    ///
    /// A literal does -- the checker types `"a"` as `Literal(String("a"))` and
    /// `0` as `Literal(Number(0))`, one value each. A `unique symbol` does, and
    /// that is what it is *for*: `TypeFlagsUniqueESSymbol` is the checker saying
    /// this is one name distinguishable from every other.
    ///
    /// An ordinary `number` or `string` does not. It is a computed index, and
    /// the fact that its *spelling* could be read as a name is a coincidence of
    /// how identifiers are stored rather than anything about the program.
    pub(super) fn names_one_member(&self, index: NodeId) -> bool {
        let Some(ty) = self.snapshot.node_types.get(&index) else {
            return false;
        };
        let Some(record) = self.snapshot.types.get(ty.0 as usize) else {
            return false;
        };
        match &record.kind {
            TypeKind::UniqueSymbol => self.ambient_in_operand(index).is_none(),
            TypeKind::Literal(_) => self
                .proven_member_name(index)
                .is_some_and(|name| self.constant_member_name(index).as_deref() == Some(&name)),
            _ => false,
        }
    }

    /// A private name used as an `in` key, which is a key this compiler can see
    /// and is the *only* key it can see completely.
    ///
    /// ```text
    /// if (value === null || typeof value !== "object" || !(#list in value))
    ///     throw new ERR_INVALID_THIS("URLSearchParams");
    /// ```
    ///
    /// [`Self::literal_key`] reads the node's type, and `#list` in this position
    /// is syntax rather than a string literal, so it answered nothing and the
    /// whole brand check refused as "a key the compiler cannot see". It is the
    /// opposite: `#list` cannot be computed, cannot be forged, and is scoped by
    /// the language to the class body that declares it, so the set of classes
    /// declaring it is knowable exactly.
    ///
    /// Six sites, all of this shape, and `URLSearchParams.#brandCheck` alone has
    /// **14 functions cascading on it** -- `append`, `get`, `getAll`, `has`,
    /// `entries`, `keys`, `values`, `sort`, `toString` and `get size` among
    /// them. `URL`'s two are the same idiom over `#record`.
    pub(super) fn private_name_key(&self, lhs: NodeId) -> Option<String> {
        (self.kind_of(lhs) == Some(syntax::PRIVATE_IDENTIFIER))
            .then(|| {
                self.node(lhs)
                    .text
                    .as_ref()
                    .and_then(|text| text.as_utf8())
                    .map(str::to_owned)
            })
            .flatten()
    }

    /// Which class a brand check belongs to, or `None` for an ordinary key:
    /// the innermost enclosing class that declares the name, as for an access
    /// ([`Self::private_declaration_at`]).
    ///
    /// Refused rather than answered when a private name has no enclosing class:
    /// that cannot parse, and guessing would be a silent wrong receiver test.
    pub(super) fn brand_owner(
        &self,
        lhs: NodeId,
        is_private: bool,
    ) -> Result<Option<TypeId>, Diagnostic> {
        if !is_private {
            return Ok(None);
        }
        let declaring = self
            .private_name_key(lhs)
            .and_then(|name| self.private_declaration_at(lhs, &name))
            .and_then(|(class, _)| self.declared_instance_type(class));
        match declaring.or_else(|| self.enclosing_class_instance(lhs)) {
            // The declaration has no layout for the backend's class test.
            // #1605 gives all instantiations the declaration's private brand.
            Some(owner) if is_a_generic_declaration(self.snapshot, owner) => Err(self.unsupported(
                lhs,
                "a private brand test with no concrete generic class instance",
            )),
            Some(owner) => Ok(Some(owner)),
            None => Err(self.unsupported(
                lhs,
                "a private name outside any class, which cannot be a brand",
            )),
        }
    }

    /// The instance type of the class whose body encloses this node.
    ///
    /// What makes a private name answerable: it is in scope only inside the
    /// class that declares it, so the class enclosing `#list in value` is the
    /// one `#list` belongs to, whatever else in the program spells it the same.
    fn enclosing_class_instance(&self, id: NodeId) -> Option<TypeId> {
        let mut at = self.node(id).parent;
        while let Some(parent) = at {
            // Only `CLASS_DECLARATION`: this schema has no separate constant
            // for a class expression, and a private name has to be inside a
            // class body to parse at all.
            if self.kind_of(parent) == Some(syntax::CLASS_DECLARATION) {
                return self.declared_instance_type(parent);
            }
            at = self.node(parent).parent;
        }
        None
    }

    /// The name and value of one property in an object literal.
    /// The name a property writes, without lowering anything.
    ///
    /// Split out so a caller can find the **slot before the value**: the name
    /// says which field this is, and the field's type is what the value should
    /// be built at. An object literal used to lower the value first and coerce
    /// it afterwards, which is the wrong order for any literal that decides
    /// nothing on its own — `{ cells: [{ a: 1 }] }` built the inner array at
    /// its own element type and met a cast it never had to make.
    ///
    /// [`Self::property_parts`] calls this rather than re-deriving the name, so
    /// the two cannot answer differently, and every shape refusal lives here.
    pub(super) fn property_name(&self, id: NodeId) -> Result<PropertyKey, Diagnostic> {
        let children = self.children(id);
        match self.kind_of(id) {
            Some(syntax::PROPERTY_ASSIGNMENT) => {
                let [name, _] = children.as_slice() else {
                    return Err(self.unsupported(id, "a property of unexpected shape"));
                };
                self.property_key(*name)
                    .ok_or_else(|| self.unsupported(*name, "a computed property name"))
            }
            Some(syntax::SHORTHAND_PROPERTY_ASSIGNMENT) => {
                let [name] = children.as_slice() else {
                    return Err(self.unsupported(id, "a shorthand property of unexpected shape"));
                };
                self.node(*name)
                    .text
                    .as_ref()
                    .and_then(|text| text.as_utf8())
                    .map(str::to_owned)
                    .map(PropertyKey::Name)
                    .ok_or_else(|| self.unsupported(*name, "a shorthand without a name"))
            }
            // Named, for the reason the statement dispatch is: a spread, an
            // accessor and a method are three features, and one message over
            // all of them ranks none.
            _ => {
                let what = self
                    .kind_of(id)
                    .and_then(nts_semantic_schema::syntax::name_of)
                    .map_or_else(
                        || "this kind of property".to_owned(),
                        |name| format!("a `{name}` in an object literal"),
                    );
                Err(self.unsupported(id, &what))
            }
        }
    }

    pub(super) fn property_parts(
        &mut self,
        id: NodeId,
        want: Option<&HirType>,
    ) -> Result<(PropertyKey, ValueId), Diagnostic> {
        let text = self.property_name(id)?;
        match self.kind_of(id) {
            Some(syntax::PROPERTY_ASSIGNMENT) => {
                let children = self.children(id);
                let [name, initializer] = children.as_slice() else {
                    return Err(self.unsupported(id, "a property of unexpected shape"));
                };
                self.evaluate_property_name(*name, &text)?;
                let value = match want {
                    Some(want) => self.lower_preserving_absence(*initializer, want)?,
                    None => self.lower_expression(*initializer)?,
                };
                Ok((text, value))
            }
            Some(syntax::SHORTHAND_PROPERTY_ASSIGNMENT) => {
                let children = self.children(id);
                let [name] = children.as_slice() else {
                    return Err(self.unsupported(id, "a shorthand property of unexpected shape"));
                };
                let value = self.lower_identifier(*name)?;
                Ok((text, value))
            }
            // `property_name` refuses every other kind above, so this cannot be
            // reached -- and saying so is what keeps the refusal in one place.
            _ => unreachable!("`property_name` refuses every other kind of property"),
        }
    }
}
