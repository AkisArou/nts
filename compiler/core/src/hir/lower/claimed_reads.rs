//! An erased value read where the checker claims a scalar.
//!
//! Three reads hand back an erased value at a type that says it is a number or a
//! boolean. A string record's entry: without `noUncheckedIndexedAccess` the
//! checker types `rec[k]` of a `Record<string, number>` as `number`, and a
//! missing key is `undefined` all the same. And a non-null assertion over an
//! erased value: `m.get(k)!` only asserts a type, so it is `undefined` where
//! `k` is missing. At a number there is no room for an absence, and unerasing
//! blindly read whatever payload the runtime put beside `undefined` -- 0 for a
//! map miss on C, LLVM and the JVM, NaN for an array miss, a stop on Wasm --
//! while the checker's type folded `=== undefined` to `false` and `typeof` to
//! "number". And a field the program can read before it writes it
//! ([`unset_fields`](super::unset_fields)): `undefined` until then.
//!
//! One question decides every such read: what its consumer does with it
//! ([`use_of`]).
//!
//! * It asks whether the value is there -- `??`, `||`, `??=`, `||=`, `&&=`,
//!   `!`, an `if` or `while` condition, a conditional's test, `&&` where its
//!   own consumer asks, `typeof`, a comparison with `null` or `undefined`.
//!   The read stays erased and the consumer answers from the tag, absence
//!   included. `(counts[w] || 0) + 1` is the idiom.
//! * It applies `ToNumber` -- arithmetic, bitwise and relational operators,
//!   unary `-`, `+` and `~`, `++` and `--`, `+` with a number, a typed array's
//!   element store. `ToNumber`'s own answer is exact there: a number is read,
//!   `undefined` is NaN and `null` is 0.
//! * It compares with a number, where `null` and `undefined` equal no number:
//!   both are NaN there, never `ToNumber`'s 0 for `null`.
//! * It has room for an absence: a parameter or a place typed `unknown`,
//!   `console.log(v)`, `String(v)`, a template. It takes the read as it came.
//! * Anything else -- a store, a return, an argument -- would see
//!   `undefined` where a number was read, so the case declines by name, in the
//!   words Wasm's own unerase uses: the program's own promise failed, as an
//!   index its `!` promised was in range does.
//!
//! A `const` bound to such a read, and asked whether it is there, holds the
//! read itself, so each use of the name is one of these ([`holds_a_claim`]):
//! `const n = counts[w]; if (n === undefined) ...`.
//!
//! In every arm a tag other than the claimed one, `undefined` or `null`
//! declines: the types said number, so anything else is a lie the program
//! told, and no conversion reproduces what JavaScript does with it (`+` would
//! concatenate a string). A string or a reference keeps the null pointer its
//! absence reads as, which a program's own `!v` and `v == null` already test.
//!
//! Where a read has a form that answers NaN for its absence -- a number
//! array's `at`, `pop` and `shift`, `codePointAt` -- and its consumer converts
//! or compares, that form is the whole answer ([`read_as_number`]).

use super::{
    Absent, BinOp, Diagnostic, FuncBuilder, HirType, ManagedType, NodeId, OpKind, Terminator, UnOp,
    ValueId, syntax,
};
use crate::hir::{
    claims::{Use, declined},
    tags,
};

/// The erased `read` produced at `at`, where the checker claims `at` is a
/// scalar, as its consumer takes it: a string record's entry, a non-null
/// assertion's operand, or a field nothing may have written.
pub(super) fn narrowed(
    builder: &mut FuncBuilder<'_>,
    at: NodeId,
    read: ValueId,
) -> Result<ValueId, Diagnostic> {
    if builder.keeps_its_tag(at, read) {
        return Ok(read);
    }
    if builder.values[read.0 as usize].ty == HirType::Erased
        && builder.kind_of(at) == Some(syntax::IDENTIFIER)
        && let Some(symbol) = builder.node(at).symbol
        && recursive_array_binding(builder, symbol).is_some()
    {
        return builder.project_recursive_array_slot(at, read);
    }
    let scalar = scalar(builder, at);
    if builder.values[read.0 as usize].ty == HirType::Erased
        && (keeps_which_absence(builder, at)
            || (builder.reads_a_nullable_entry(at) || builder.missing_literal_entry(at))
                && keeps_an_absence(builder, at, None))
    {
        return Ok(read);
    }
    let (Some((tag, what)), HirType::Erased) = (scalar, &builder.values[read.0 as usize].ty) else {
        return builder.narrowed(at, read);
    };
    let use_ = use_of(builder, at);
    if use_ == Use::Asks || passes_held_receiver_as_erased(builder, at) {
        return Ok(read);
    }
    let answer = builder.copy_answer(at);
    // Arithmetic takes the claim as the number it converts to, below.
    let keeps = answer.is_some() || use_.null_reads_as(tag).is_none() && claimed(builder, at);
    if keeps && keeps_an_absence(builder, at, answer.as_ref()) {
        return Ok(read);
    }
    let Some(null_is) = use_.null_reads_as(tag) else {
        // A pointer has room for the one absence `&&` kept, which is what its
        // reader would find there. It has none for a value of another kind,
        // and cannot say which of two absences it is.
        if let Some(want) = builder.type_of(at).filter(HirType::is_managed)
            && answer
                .is_some_and(|answer| answer.kept.is_some() && !(answer.null && answer.undefined))
            && !builder.reads_through(at)
        {
            stop_unless_carried(builder, at, read, (&[tag], None, &want), what);
            return builder.narrowed(at, read);
        }
        let held = tag_of(builder, at, read);
        let other = compare(builder, at, held, BinOp::Ne, tag);
        super::assertions::decline_when(builder, at, other, what);
        return builder.narrowed(at, read);
    };
    let number = to_number(builder, at, read, (null_is, what));
    match builder.type_of(at) {
        Some(want @ HirType::Int { .. }) => builder.coerce(number, &want, at),
        _ => Ok(number),
    }
}

/// Whether the consumer of `at` has room for the absences of a claim, or of
/// `answer`, what a generic copy handed back: it asks, or writes the value's text, or puts it
/// where a type admits what the copy may have answered.
pub(super) fn keeps_an_absence(
    builder: &FuncBuilder<'_>,
    at: NodeId,
    answer: Option<&super::generic_results::Answer>,
) -> bool {
    let expected = builder.expecting_at == Some(builder.through_parentheses(at))
        && builder.expecting == Some(HirType::Erased);
    expected
        || matches!(use_of(builder, at), Use::Asks | Use::Text)
        || builder.discards_result(at)
        || builder.fills_an_answer(at)
        || prints(builder, at)
        || answer
            .is_some_and(|answer| builder.destination_admits(at, (answer.null, answer.undefined)))
}

/// Whether only the text of `at` is taken: it is joined to a string, or is an
/// argument of `console.log(v)` or `String(v)`.
fn prints(builder: &FuncBuilder<'_>, at: NodeId) -> bool {
    let mut argument = at;
    while let Some(parent) = builder.syntactic_parent(argument) {
        if builder.kind_of(parent) == Some(syntax::PARENTHESIZED_EXPRESSION) {
            argument = parent;
            continue;
        }
        if builder.kind_of(parent) == Some(syntax::BINARY_EXPRESSION) {
            let [left, operator, right] = builder.children(parent)[..] else {
                return false;
            };
            let other = if left == argument { right } else { left };
            let string = HirType::Managed(ManagedType::String);
            return matches!(
                builder.kind_of(operator),
                Some(syntax::PLUS_TOKEN | syntax::PLUS_EQUALS_TOKEN)
            ) && builder.type_of(other) == Some(string);
        }
        if builder.kind_of(parent) != Some(syntax::CALL_EXPRESSION) {
            return false;
        }
        return builder.invocation(parent).is_some_and(|site| {
            site.callee != argument
                && (builder.console_method(site.callee).is_some()
                    || builder
                        .builtin_global_reference(site.callee)
                        .is_some_and(|global| global.name == "String"))
        });
    }
    false
}

/// A cast-family value remains tagged until its consumer needs a native
/// payload. A scalar/string read checks that payload; a container additionally
/// needs the family's uniform source storage contract, not merely object tag.
pub(super) fn family_read(
    builder: &mut FuncBuilder<'_>,
    at: NodeId,
    read: ValueId,
    face: super::TypeId,
    member: &super::PropertyKey,
) -> Result<ValueId, Diagnostic> {
    let Some(schema) = builder.snapshot.node_types.get(&at).copied() else {
        return Ok(read);
    };
    let Some(want) = builder.represent(schema) else {
        return Ok(read);
    };
    if matches!(want, HirType::Erased | HirType::Void | HirType::Never)
        || use_of(builder, at) == Use::Asks
    {
        return Ok(read);
    }
    let what = format!(
        "the field `{member}` read through structural cast {} with a result of a different kind",
        builder.hierarchy.cast_descriptions[&face]
    );
    if want == HirType::NUMBER
        && let Some(null_is) = use_of(builder, at).null_reads_as(tags::NUMBER)
    {
        return Ok(to_number(builder, at, read, (null_is, &what)));
    }
    let simple = matches!(
        want,
        HirType::Bool
            | HirType::Float { .. }
            | HirType::Int { .. }
            | HirType::BigInt
            | HirType::Managed(super::ManagedType::String | super::ManagedType::Symbol)
    );
    let uniform = builder
        .hierarchy
        .access_families
        .get(face, member)
        .and_then(|family| family.read_type)
        .and_then(|ty| builder.represent(ty))
        == Some(want.clone());
    if !(simple || want.is_managed() && uniform) {
        return Err(builder.unsupported(at, &format!("a field `{member}` read through structural cast {} without a uniform native storage contract", builder.hierarchy.cast_descriptions[&face])));
    }
    checked_family_payload(builder, at, read, schema, want, &what)
}

fn checked_family_payload(
    builder: &mut FuncBuilder<'_>,
    at: NodeId,
    read: ValueId,
    schema: super::TypeId,
    want: HirType,
    what: &str,
) -> Result<ValueId, Diagnostic> {
    let wanted_tag = tags::of_representation(&want).ok_or_else(|| {
        builder.unsupported(
            at,
            "a claimed read whose representation has no single runtime tag",
        )
    })?;
    stop_unless_carried(
        builder,
        at,
        read,
        (&[wanted_tag], Some(schema), &want),
        what,
    );
    builder.materialize(at, &want)?;
    Ok(builder.push(OpKind::unerase(read), want, builder.origin(at)))
}

/// Stop by name where the erased `read` does not carry what `want` holds, a
/// type `schema` states: one of `accepted`'s tags, or an absence `schema`
/// declares and a pointer can hold -- either, where no type is in hand to say
/// which.
/// Stops by name unless `read` carries one of the `accepted` tags.
pub(super) fn stop_unless_tagged(
    builder: &mut FuncBuilder<'_>,
    at: NodeId,
    read: ValueId,
    accepted: &[u32],
    what: &str,
) {
    let held = tag_of(builder, at, read);
    let origin = builder.origin(at);
    let mut other = builder.push(OpKind::ConstBool(true), HirType::Bool, origin.clone());
    for &tag in accepted {
        let differs = compare(builder, at, held, BinOp::Ne, tag);
        other = builder.push(
            OpKind::Binary {
                op: BinOp::BitAnd,
                lhs: other,
                rhs: differs,
            },
            HirType::Bool,
            origin.clone(),
        );
    }
    super::assertions::decline_when(builder, at, other, what);
}

fn stop_unless_carried(
    builder: &mut FuncBuilder<'_>,
    at: NodeId,
    read: ValueId,
    (accepted, schema, want): (&[u32], Option<super::TypeId>, &HirType),
    what: &str,
) {
    let mut allowed = accepted.to_vec();
    // Pointer storage can represent one declared absence. Keep that same
    // source contract at its checked read, never accepting other payload tags.
    if want.is_managed() {
        match schema.map(|ty| &builder.snapshot.types[ty.0 as usize].kind) {
            Some(super::TypeKind::Union(members)) => {
                allowed.extend(members.iter().filter_map(|&member| {
                    super::absence_of_member(builder.snapshot, member).map(
                        |absence| match absence {
                            super::Absence::Null => tags::NULL,
                            super::Absence::Undefined => tags::UNDEFINED,
                        },
                    )
                }));
            }
            Some(_) => {}
            None => allowed.extend([tags::NULL, tags::UNDEFINED]),
        }
    }
    let held = tag_of(builder, at, read);
    let mut matches: Option<ValueId> = None;
    for tag in allowed {
        let is = compare(builder, at, held, BinOp::Eq, tag);
        matches = Some(match matches {
            None => is,
            Some(matches) => builder.push(
                OpKind::Binary {
                    op: BinOp::BitOr,
                    lhs: matches,
                    rhs: is,
                },
                HirType::Bool,
                builder.origin(at),
            ),
        });
    }
    let Some(matches) = matches else { return };
    let reject = builder.push(
        OpKind::Unary {
            op: super::UnOp::Not,
            operand: matches,
        },
        HirType::Bool,
        builder.origin(at),
    );
    super::assertions::decline_when(builder, at, reject, what);
}

/// Stop by name where the erased `read`, about to be stored as a `want` that
/// `schema` states, carries another kind of value.
///
/// For a store whose readers take the stated type's word: a `Map`'s value,
/// which `get` hands back at that type, and a promise's, which its reactions
/// do. A walk's read keeps the run-time type instead ([`crate::hir::claims`]).
pub(super) fn stop_a_lie(
    builder: &mut FuncBuilder<'_>,
    at: NodeId,
    read: ValueId,
    schema: Option<super::TypeId>,
    want: &HirType,
) {
    let Some(tag) = crate::hir::claims::claimed_tag(want) else {
        return;
    };
    let accepted = crate::hir::claims::accepted(tag);
    stop_unless_carried(builder, at, read, (accepted, schema, want), declined(tag));
}

/// Whether `node` may retain a tag when its consumer observes its kind.
/// Inspect the lowered value before reading the tag, since a generic copy
/// can hold that same type in a nullable pointer.
pub(super) fn stays_erased(builder: &FuncBuilder<'_>, node: NodeId) -> bool {
    let mut read = node;
    while builder.kind_of(read) == Some(syntax::PARENTHESIZED_EXPRESSION) {
        let Some(&inner) = builder.children(read).first() else {
            return false;
        };
        read = inner;
    }
    ((claimed(builder, read)
        || builder
            .answered_type(read)
            .is_some_and(|stored| stored == HirType::Erased)
        || super::assertions::forwarded::parameter(builder, read).is_some())
        && asks(builder, read))
        || keeps_which_absence(builder, read)
        || builder.asks_an_unassigned_binding(read)
}

/// Whether `node` reads an entry whose type admits `null`, or the name of one,
/// and its consumer tells `null` from `undefined`. A null pointer is both, so
/// the read keeps its tag for that consumer.
fn keeps_which_absence(builder: &FuncBuilder<'_>, node: NodeId) -> bool {
    tells_absences_apart(builder, node)
        && (builder.reads_a_nullable_entry(node)
            || builder.kind_of(node) == Some(syntax::IDENTIFIER)
                && scalar(builder, node).is_none()
                && builder
                    .node(node)
                    .symbol
                    .is_some_and(|symbol| names_a_claim(builder, symbol)))
}

/// Whether the consumer of `node` answers differently for the two absences: a
/// strict comparison with one of them, `typeof`, or a name asked either.
fn tells_absences_apart(builder: &FuncBuilder<'_>, node: NodeId) -> bool {
    let mut at = node;
    while let Some(parent) = builder.syntactic_parent(at) {
        match builder.kind_of(parent) {
            Some(syntax::PARENTHESIZED_EXPRESSION) => at = parent,
            Some(syntax::TYPE_OF_EXPRESSION) => return true,
            Some(syntax::VARIABLE_DECLARATION) => return holds_a_claim(builder, parent),
            Some(syntax::BINARY_EXPRESSION) => {
                let [left, operator, right] = builder.children(parent)[..] else {
                    return false;
                };
                let other = if left == at { right } else { left };
                return matches!(
                    builder.kind_of(operator),
                    Some(
                        syntax::EQUALS_EQUALS_EQUALS_TOKEN
                            | syntax::EXCLAMATION_EQUALS_EQUALS_TOKEN
                    )
                ) && absent_literal(builder, builder.through_parentheses(other));
            }
            _ => return false,
        }
    }
    false
}

/// Whether `read`, which has a form answering NaN where it is absent, is the
/// operand of a claimed `!` whose consumer converts it to a number or compares
/// it with one. NaN is exactly what `undefined` is there, so that form is the
/// whole answer and the read costs nothing: `xs.at(-1)! + 1`,
/// `s.codePointAt(i)! === 65`.
pub(super) fn read_as_number(builder: &FuncBuilder<'_>, read: NodeId) -> bool {
    let mut at = read;
    while let Some(parent) = builder.syntactic_parent(at) {
        match builder.kind_of(parent) {
            Some(syntax::PARENTHESIZED_EXPRESSION) => at = parent,
            Some(syntax::NON_NULL_EXPRESSION) => {
                return claimed(builder, parent)
                    && scalar(builder, parent).is_some_and(|(tag, _)| tag == tags::NUMBER)
                    && matches!(use_of(builder, parent), Use::Numeric | Use::Equal);
            }
            _ => return false,
        }
    }
    false
}

/// Whether `read` is one of the three claimed reads, at a scalar type.
fn claimed(builder: &FuncBuilder<'_>, read: NodeId) -> bool {
    let kind = builder.kind_of(read);
    if !matches!(
        kind,
        Some(
            syntax::NON_NULL_EXPRESSION
                | syntax::ELEMENT_ACCESS_EXPRESSION
                | syntax::PROPERTY_ACCESS_EXPRESSION
                | syntax::IDENTIFIER
        )
    ) || scalar(builder, read).is_none()
    {
        return false;
    }
    let parts = builder.children(read);
    let base = parts.first().and_then(|first| builder.type_of(*first));
    match kind {
        Some(syntax::NON_NULL_EXPRESSION) => base == Some(HirType::Erased),
        Some(syntax::ELEMENT_ACCESS_EXPRESSION | syntax::PROPERTY_ACCESS_EXPRESSION) => {
            (matches!(base, Some(HirType::Managed(ManagedType::Table(..))))
                || builder.reads_an_unset_member(read))
                && !parts
                    .iter()
                    .any(|part| builder.kind_of(*part) == Some(syntax::QUESTION_DOT_TOKEN))
        }
        Some(syntax::IDENTIFIER) => builder
            .node(read)
            .symbol
            .is_some_and(|symbol| names_a_claim(builder, symbol)),
        _ => false,
    }
}

/// Whether `symbol` is a `const` that holds a claimed read as it came
/// ([`holds_a_claim`]), so that reading its name is reading the claim.
pub(super) fn names_a_claim(
    builder: &FuncBuilder<'_>,
    symbol: nts_semantic_schema::SymbolId,
) -> bool {
    matches!(
        builder.snapshot.symbols[symbol.0 as usize].declarations[..],
        [declaration] if holds_a_claim(builder, declaration)
            || holds_an_element(builder, declaration, symbol)
    )
}

/// Whether `declaration` is a name a pattern gives a field that can be unset,
/// or an element that may not be there, at a scalar type: `const [a, b] = gen()` types `b` as the
/// generator's `number` however few it yields. It holds the element as it came,
/// where nothing assigns it again and no closure or module slot, whose storage
/// is the scalar's, holds it.
fn holds_an_element(
    builder: &FuncBuilder<'_>,
    declaration: NodeId,
    symbol: nts_semantic_schema::SymbolId,
) -> bool {
    let element = if builder.kind_of(declaration) == Some(syntax::BINDING_ELEMENT) {
        declaration
    } else {
        match builder.syntactic_parent(declaration) {
            Some(parent) if builder.kind_of(parent) == Some(syntax::BINDING_ELEMENT) => parent,
            _ => return false,
        }
    };
    let Some((_, name, None)) = super::binding_element_parts(builder, element) else {
        return false;
    };
    let owner = super::closed_calls::enclosing_function(builder, element);
    builder.node(name).symbol == Some(symbol)
        && scalar(builder, name).is_some()
        && builder.syntactic_parent(element).is_some_and(|pattern| {
            super::pattern_stepping::steps_an_arrival(builder, pattern)
                || super::pattern_stepping::names_an_index(builder, element)
                || builder.reads_an_unset_member(element)
        })
        && owner.is_some()
        && !super::module_bindings::reassigned_anywhere(builder, name)
        && builder
            .snapshot
            .mentions_of(symbol)
            .iter()
            .all(|&at| super::closed_calls::enclosing_function(builder, at) == owner)
}

/// The erased `read` of an element a pattern gives `target`, as `target` holds
/// it: itself where the name holds a claim ([`names_a_claim`]). Any other place
/// has the storage its type says, so an element that is not of that type, one
/// that is not there above all, stops by name.
pub(super) fn element(
    builder: &mut FuncBuilder<'_>,
    target: NodeId,
    read: ValueId,
) -> Result<ValueId, Diagnostic> {
    if builder
        .node(target)
        .symbol
        .is_some_and(|symbol| names_a_claim(builder, symbol))
    {
        return Ok(read);
    }
    let present =
        matches!(builder.type_of(target), Some(HirType::Managed(_)))
            && builder.snapshot.node_types.get(&target).is_some_and(|ty| {
                super::absent_of_result(builder.snapshot, *ty) == Absent::Impossible
            });
    if present && builder.values[read.0 as usize].ty == HirType::Erased {
        let held = tag_of(builder, target, read);
        for tag in [tags::UNDEFINED, tags::NULL] {
            let absent = compare(builder, target, held, BinOp::Eq, tag);
            super::assertions::decline_when(
                builder,
                target,
                absent,
                "an element of an array pattern that is not there, where its type says it is",
            );
        }
    }
    narrowed(builder, target, read)
}

/// Whether `declaration` is `const held = rec[k]` and the program asks `held`
/// whether it is there. The name holds the value the read answered, absence
/// included, and each use of it is a use of the read.
///
/// A builtin receiver is observed by tag even through a closure. Other
/// consumers currently retain the read within one function.
pub(super) fn holds_a_claim(builder: &FuncBuilder<'_>, declaration: NodeId) -> bool {
    if builder.kind_of(declaration) != Some(syntax::VARIABLE_DECLARATION)
        || builder.declaration_kind(declaration) != nts_semantic_schema::VariableKind::Const
    {
        return false;
    }
    let Some([Some(name), _, _, Some(initializer)]) = builder.child_slots::<4>(declaration) else {
        return false;
    };
    let initializer = builder.through_parentheses(initializer);
    let Some(symbol) = builder.node(name).symbol else {
        return false;
    };
    // An entry whose type admits `null` is held tagged only for a mention that
    // tells the two absences apart.
    let nullable = builder.reads_a_nullable_entry(initializer);
    let recursive = recursive_array_claim(builder, initializer).is_some();
    if builder.kind_of(name) != Some(syntax::IDENTIFIER)
        || builder.kind_of(initializer) == Some(syntax::IDENTIFIER)
        || !(nullable || claimed(builder, initializer) || recursive)
    {
        return false;
    }
    let asked = |at| {
        if nullable {
            tells_absences_apart(builder, at)
        } else {
            asks(builder, at) || recursive && tests_array(builder, at)
        }
    };
    let owner = super::closed_calls::enclosing_function(builder, declaration);
    let mentions = builder.snapshot.mentions_of(symbol);
    (!builder.is_module_scope(declaration) && has_intrinsic_receiver_use(builder, symbol))
        || owner.is_some()
            && mentions
                .iter()
                .all(|&at| super::closed_calls::enclosing_function(builder, at) == owner)
            && mentions
                .iter()
                .any(|&at| at != name && at != declaration && asked(at))
}

fn recursive_array_claim(builder: &FuncBuilder<'_>, initializer: NodeId) -> Option<HirType> {
    // An optional chain already carries its own missing result.
    if !builder.reads_tagged_recursive_array_slot(initializer) || builder.pending_chain(initializer)
    {
        return None;
    }
    builder
        .type_of(initializer)
        .filter(|ty| matches!(ty, HirType::Managed(ManagedType::Array(_))))
}

fn recursive_array_binding(
    builder: &FuncBuilder<'_>,
    symbol: nts_semantic_schema::SymbolId,
) -> Option<HirType> {
    let [declaration] = builder.snapshot.symbols[symbol.0 as usize].declarations[..] else {
        return None;
    };
    let [_, _, _, Some(initializer)] = builder.child_slots::<4>(declaration)? else {
        return None;
    };
    recursive_array_claim(builder, builder.through_parentheses(initializer))
}

fn array_test_argument(builder: &FuncBuilder<'_>, call: NodeId) -> Option<NodeId> {
    let site = builder.invocation(call)?;
    let (global, member) = builder.builtin_global_member(site.callee)?;
    let arguments = site.arguments(builder);
    let [argument] = arguments.as_slice() else {
        return None;
    };
    (global.name == "Array" && member == "isArray").then_some(*argument)
}

fn tests_array(builder: &FuncBuilder<'_>, at: NodeId) -> bool {
    let value = builder.replay_outer_value(at);
    builder
        .syntactic_parent(value)
        .is_some_and(|call| array_test_argument(builder, call) == Some(value))
}

pub(super) fn tested_recursive_array(
    builder: &FuncBuilder<'_>,
    condition: NodeId,
) -> Option<(u32, HirType)> {
    let argument = array_test_argument(builder, builder.through_parentheses(condition))?;
    let argument = builder.through_parentheses(argument);
    if builder.kind_of(argument) != Some(syntax::IDENTIFIER) {
        return None;
    }
    let symbol = builder.node(argument).symbol?;
    let want = recursive_array_binding(builder, symbol)?;
    (builder.type_of(argument).as_ref() == Some(&want)).then_some((symbol.0, want))
}

fn has_intrinsic_receiver_use(
    builder: &FuncBuilder<'_>,
    symbol: nts_semantic_schema::SymbolId,
) -> bool {
    builder.snapshot.mentions_of(symbol).iter().any(|&at| {
        let at = builder.replay_outer_value(at);
        builder
            .syntactic_parent(at)
            .is_some_and(|call| builder.is_intrinsic_receiver_argument(call, at))
    })
}

/// An erased argument can already carry every result of the original read.
fn passes_held_receiver_as_erased(builder: &FuncBuilder<'_>, at: NodeId) -> bool {
    builder.expecting_at == Some(at)
        && builder.expecting == Some(HirType::Erased)
        && builder.kind_of(at) == Some(syntax::IDENTIFIER)
        && builder
            .node(at)
            .symbol
            .is_some_and(|symbol| has_intrinsic_receiver_use(builder, symbol))
}

/// The tag a read at `at` must carry and the stop's words, where its type is
/// a scalar with no room for an absence. A generic copy's answer has none at a
/// reference either: its pointer could not say which absence it was.
fn scalar(builder: &FuncBuilder<'_>, at: NodeId) -> Option<(u32, &'static str)> {
    let claimed = builder.type_of(at)?;
    match claimed {
        HirType::Float { .. } | HirType::Int { .. } => Some((tags::NUMBER, declined(tags::NUMBER))),
        HirType::Bool => Some((tags::BOOLEAN, declined(tags::BOOLEAN))),
        HirType::BigInt => Some((tags::BIGINT, declined(tags::BIGINT))),
        _ if builder.answered_type(at) == Some(HirType::Erased) => {
            crate::hir::claims::claimed_tag(&claimed).map(|tag| (tag, declined(tag)))
        }
        _ => None,
    }
}

/// What the consumer of the expression at `node`, through any parentheses,
/// does with it.
pub(super) fn use_of(builder: &FuncBuilder<'_>, node: NodeId) -> Use {
    classify_use(builder, node, true)
}

/// Whether the consumer asks a question that an absence can answer. Type
/// selection itself asks this, so the question must not need another type.
pub(super) fn asks(builder: &FuncBuilder<'_>, node: NodeId) -> bool {
    classify_use(builder, node, false) == Use::Asks
}

/// Whether keeping the left operand of `&&` or `&&=` may yield undefined.
pub(super) fn and_accepts_absence(builder: &FuncBuilder<'_>, node: NodeId) -> bool {
    builder.expecting_at == Some(builder.through_parentheses(node))
        && builder.expecting == Some(HirType::Erased)
        || builder.discards_result(node)
        || asks(builder, node)
}

fn classify_use(builder: &FuncBuilder<'_>, node: NodeId, numeric_types: bool) -> Use {
    let mut at = node;
    let Some(mut parent) = builder.syntactic_parent(at) else {
        return Use::Other;
    };
    while builder.kind_of(parent) == Some(syntax::PARENTHESIZED_EXPRESSION) {
        at = parent;
        let Some(next) = builder.syntactic_parent(at) else {
            return Use::Other;
        };
        parent = next;
    }
    let parts = builder.children(parent);
    match builder.kind_of(parent) {
        Some(syntax::BINARY_EXPRESSION) => match parts[..] {
            // `v && w` is `v` where `v` is falsy, so it asks only where its own
            // consumer does: the condition `v && w ? a : b`.
            [left, operator, _]
                if left == at
                    && matches!(
                        builder.kind_of(operator),
                        Some(
                            syntax::AMPERSAND_AMPERSAND_TOKEN
                                | syntax::AMPERSAND_AMPERSAND_EQUALS_TOKEN
                        )
                    )
                    && and_accepts_absence(builder, parent) =>
            {
                Use::Asks
            }
            [left, operator, right] => {
                binary_use(builder, (left, operator, right), at, numeric_types)
            }
            _ => Use::Other,
        },
        Some(syntax::TYPE_OF_EXPRESSION | syntax::VOID_EXPRESSION) => Use::Asks,
        Some(syntax::PREFIX_UNARY_EXPRESSION) => match builder.node(parent).data {
            nts_semantic_schema::NodeData::Children { small, .. }
                if small & syntax::prefix_operator::MASK
                    == syntax::prefix_operator::EXCLAMATION =>
            {
                Use::Asks
            }
            _ => Use::Numeric,
        },
        Some(syntax::POSTFIX_UNARY_EXPRESSION) => Use::Numeric,
        Some(
            syntax::PROPERTY_ACCESS_EXPRESSION
            | syntax::ELEMENT_ACCESS_EXPRESSION
            | syntax::CALL_EXPRESSION,
        ) if builder.optional_chain_link(parent) == (Some(at), true) => Use::Asks,
        Some(syntax::CALL_EXPRESSION) if builder.is_intrinsic_receiver_argument(parent, at) => {
            Use::Asks
        }
        // A tagged template passes its substitution to the tag as an argument.
        Some(syntax::TEMPLATE_SPAN)
            if parts.first() == Some(&at) && builder.operand_parent(at) == Some(parent) =>
        {
            Use::Text
        }
        // Held as it came, for the name's own uses to take.
        Some(syntax::VARIABLE_DECLARATION) if holds_a_claim(builder, parent) => Use::Asks,
        // The condition, which is tested for truthiness and nothing else.
        Some(syntax::IF_STATEMENT | syntax::WHILE_STATEMENT | syntax::CONDITIONAL_EXPRESSION)
            if parts.first() == Some(&at) =>
        {
            Use::Asks
        }
        _ => Use::Other,
    }
}

/// [`use_of`] where the consumer is a binary operator and `at` one operand.
fn binary_use(
    builder: &FuncBuilder<'_>,
    (left, operator, right): (NodeId, NodeId, NodeId),
    at: NodeId,
    numeric_types: bool,
) -> Use {
    let other = if left == at { right } else { left };
    let number = || {
        numeric_types
            && matches!(
                builder.type_of(other),
                Some(HirType::Float { .. } | HirType::Int { .. })
            )
    };
    match builder.kind_of(operator) {
        Some(
            syntax::QUESTION_QUESTION_TOKEN
            | syntax::BAR_BAR_TOKEN
            | syntax::QUESTION_QUESTION_EQUALS_TOKEN
            | syntax::BAR_BAR_EQUALS_TOKEN,
        ) if left == at => Use::Asks,
        Some(
            syntax::EQUALS_EQUALS_TOKEN
            | syntax::EQUALS_EQUALS_EQUALS_TOKEN
            | syntax::EXCLAMATION_EQUALS_TOKEN
            | syntax::EXCLAMATION_EQUALS_EQUALS_TOKEN,
        ) => {
            if absent_literal(builder, other) {
                Use::Asks
            } else if number()
                && builder
                    .unassigned_read(builder.through_parentheses(other))
                    .is_none()
            {
                Use::Equal
            } else {
                Use::Other
            }
        }
        Some(syntax::PLUS_TOKEN | syntax::PLUS_EQUALS_TOKEN) if number() => Use::Numeric,
        Some(
            syntax::MINUS_TOKEN
            | syntax::ASTERISK_TOKEN
            | syntax::ASTERISK_ASTERISK_TOKEN
            | syntax::SLASH_TOKEN
            | syntax::PERCENT_TOKEN
            | syntax::AMPERSAND_TOKEN
            | syntax::BAR_TOKEN
            | syntax::CARET_TOKEN
            | syntax::LESS_THAN_LESS_THAN_TOKEN
            | syntax::GREATER_THAN_GREATER_THAN_TOKEN
            | syntax::GREATER_THAN_GREATER_THAN_GREATER_THAN_TOKEN
            | syntax::LESS_THAN_TOKEN
            | syntax::GREATER_THAN_TOKEN
            | syntax::LESS_THAN_EQUALS_TOKEN
            | syntax::GREATER_THAN_EQUALS_TOKEN
            | syntax::MINUS_EQUALS_TOKEN
            | syntax::ASTERISK_EQUALS_TOKEN
            | syntax::ASTERISK_ASTERISK_EQUALS_TOKEN
            | syntax::SLASH_EQUALS_TOKEN
            | syntax::PERCENT_EQUALS_TOKEN
            | syntax::AMPERSAND_EQUALS_TOKEN
            | syntax::BAR_EQUALS_TOKEN
            | syntax::CARET_EQUALS_TOKEN
            | syntax::LESS_THAN_LESS_THAN_EQUALS_TOKEN
            | syntax::GREATER_THAN_GREATER_THAN_EQUALS_TOKEN
            | syntax::GREATER_THAN_GREATER_THAN_GREATER_THAN_EQUALS_TOKEN,
        ) => Use::Numeric,
        // A typed array's element store applies ToNumber to what it stores.
        Some(syntax::EQUALS_TOKEN) if right == at && typed_array_element(builder, left) => {
            Use::Numeric
        }
        _ => Use::Other,
    }
}

fn typed_array_element(builder: &FuncBuilder<'_>, node: NodeId) -> bool {
    builder.kind_of(node) == Some(syntax::ELEMENT_ACCESS_EXPRESSION)
        && builder.children(node).first().is_some_and(|array| {
            matches!(
                builder.type_of(*array),
                Some(HirType::Managed(ManagedType::View(_)))
            )
        })
}

/// `null` or `undefined`, written.
pub(super) fn absent_literal(builder: &FuncBuilder<'_>, node: NodeId) -> bool {
    builder.kind_of(node) == Some(syntax::NULL_KEYWORD) || builder.is_the_undefined_literal(node)
}

/// The number an erased `read` is for a consumer that converts it: its payload
/// where its tag is a number, NaN for `undefined`, `null_is` for `null`; any
/// other tag declines by name with `what`.
fn to_number(
    builder: &mut FuncBuilder<'_>,
    at: NodeId,
    read: ValueId,
    (null_is, what): (f64, &str),
) -> ValueId {
    let origin = builder.origin(at);
    let held = tag_of(builder, at, read);
    let is_number = compare(builder, at, held, BinOp::Eq, tags::NUMBER);
    let merge = builder.new_block();
    let result = builder.push_block_param(merge, HirType::NUMBER, origin.clone());
    let present = builder.new_block();
    let absent = builder.new_block();
    builder.terminate(Terminator::Branch {
        cond: is_number,
        then_target: present,
        then_args: Vec::new(),
        else_target: absent,
        else_args: Vec::new(),
    });
    // The unerase only where the tag says number, which licenses it.
    builder.switch_to(present);
    let number = builder.push(OpKind::unerase(read), HirType::NUMBER, origin.clone());
    builder.terminate(Terminator::Jump {
        target: merge,
        args: vec![number],
    });
    builder.switch_to(absent);
    let undefined = compare(builder, at, held, BinOp::Eq, tags::UNDEFINED);
    let null = compare(builder, at, held, BinOp::Eq, tags::NULL);
    let either = builder.push(
        OpKind::Binary {
            op: BinOp::BitOr,
            lhs: undefined,
            rhs: null,
        },
        HirType::Bool,
        origin.clone(),
    );
    let neither = builder.push(
        OpKind::Unary {
            op: UnOp::Not,
            operand: either,
        },
        HirType::Bool,
        origin.clone(),
    );
    super::assertions::decline_when(builder, at, neither, what);
    let when_null = builder.push(OpKind::ConstFloat(null_is), HirType::NUMBER, origin.clone());
    let undefined_block = branch(builder, null, (merge, when_null));
    builder.switch_to(undefined_block);
    let nan = builder.push(OpKind::ConstFloat(f64::NAN), HirType::NUMBER, origin);
    builder.terminate(Terminator::Jump {
        target: merge,
        args: vec![nan],
    });
    builder.switch_to(merge);
    result
}

/// Where `cond` holds, jump to `merge` with `value`, a constant; the block
/// where it does not, for the caller to fill.
fn branch(
    builder: &mut FuncBuilder<'_>,
    cond: ValueId,
    (merge, value): (super::BlockId, ValueId),
) -> super::BlockId {
    let taken = builder.new_block();
    let not_taken = builder.new_block();
    builder.terminate(Terminator::Branch {
        cond,
        then_target: taken,
        then_args: Vec::new(),
        else_target: not_taken,
        else_args: Vec::new(),
    });
    builder.switch_to(taken);
    builder.terminate(Terminator::Jump {
        target: merge,
        args: vec![value],
    });
    not_taken
}

fn tag_of(builder: &mut FuncBuilder<'_>, at: NodeId, read: ValueId) -> ValueId {
    let origin = builder.origin(at);
    builder.push(
        OpKind::TagOf { value: read },
        HirType::Int {
            bits: 32,
            signed: false,
        },
        origin,
    )
}

fn compare(
    builder: &mut FuncBuilder<'_>,
    at: NodeId,
    held: ValueId,
    op: BinOp,
    tag: u32,
) -> ValueId {
    let origin = builder.origin(at);
    let expected = builder.push(
        OpKind::ConstInt(i128::from(tag)),
        HirType::Int {
            bits: 32,
            signed: false,
        },
        origin.clone(),
    );
    builder.push(
        OpKind::Binary {
            op,
            lhs: held,
            rhs: expected,
        },
        HirType::Bool,
        origin,
    )
}
