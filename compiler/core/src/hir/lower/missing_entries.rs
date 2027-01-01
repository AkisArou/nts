//! A string record's entry read where the checker claims a reference.
//!
//! `rec[k]` of a `Record<string, Cell>` is `undefined` where nobody wrote `k`,
//! and without `noUncheckedIndexedAccess` its type is `Cell`. The scalar form
//! of that false claim is [`claimed_reads`](super::claimed_reads)'s. A reference has room for the
//! absence, the null pointer, and only its type leaves it out. So the read
//! keeps its pointer, and this module answers for the type: the value may be
//! `undefined` ([`FuncBuilder::absences_of`]). Each consumer then takes it as
//! it takes a `Cell | undefined`: a comparison is a null test, a member read
//! tests once and throws the `TypeError` node throws, and a consumer that only
//! passes the pointer on has nothing to test.
//!
//! A name holds the claim too, whatever gives it: `let cell = rec[k]`, a later
//! `cell = rec[k]`, `const cell = found ? rec[k] : other`, a parameter some
//! call passes `rec[k]`, or what a function returning `rec[k]` answers. They
//! are read off the program's syntax once ([`sources`]). Whether a read is of a
//! record is asked of its base's type, which a generic copy decides.
//! A call through a function value gives its arguments to every body that can
//! supply that value. Each body can then interpret a missing reference as
//! undefined, including when it erases the reference again.
//!
//! A field the program can read before it writes it is the same null pointer
//! ([`unset_fields`](super::unset_fields)), and its reads are claims like an
//! entry's.
//!
//! An entry given to a literal can determine the type of its slot through
//! [`kept_falsy`](super::kept_falsy). A later assignment such as `box.cell =
//! rec[k]` stores the pointer, and `box.cell` is read as the `Cell` its type says.
//!
//! Where the entry's own type admits `null`, one null pointer would mean both
//! absences. [`claimed_reads`](super::claimed_reads) keeps such a read tagged where its consumer
//! tells the two apart, and it is the pointer everywhere else.

use rustc_hash::{FxHashMap, FxHashSet};

use nts_semantic_schema::{NodeData, SemanticSnapshot, SymbolId, TypeKind, walk};

use super::{FuncBuilder, HirType, LoweringSnapshot, NodeId, property_keys, syntax};

/// A name, a function's result, or the result of a call through a value.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Holder {
    Name(SymbolId),
    Answer(NodeId),
    Call(NodeId),
}

/// Per holder, the reads of a member its value can come from.
pub(super) type Sources = FxHashMap<Holder, Vec<NodeId>>;

/// What an expression answers as it is, with nothing computed from it.
enum Leaf {
    Read(NodeId),
    Held(Holder),
    Value(NodeId),
}

/// The reads and holders whose value the expression at `node` may answer.
fn leaves(snapshot: &SemanticSnapshot, node: NodeId, present_alternatives: bool) -> Vec<Leaf> {
    let mut found = Vec::new();
    let mut pending = vec![node];
    let child = |at, name| walk::child(snapshot, at, name);
    while let Some(at) = pending.pop() {
        match walk::kind_of(snapshot, at) {
            Some(
                syntax::PARENTHESIZED_EXPRESSION
                | syntax::AS_EXPRESSION
                | syntax::SATISFIES_EXPRESSION
                | syntax::NON_NULL_EXPRESSION,
            ) => pending.extend(child(at, "expression")),
            Some(syntax::CONDITIONAL_EXPRESSION) => {
                pending.extend(child(at, "whenTrue"));
                pending.extend(child(at, "whenFalse"));
            }
            Some(syntax::BINARY_EXPRESSION) => {
                match child(at, "operatorToken").and_then(|token| walk::kind_of(snapshot, token)) {
                    // `a && b` is `a` where `a` is absent.
                    Some(
                        syntax::AMPERSAND_AMPERSAND_TOKEN
                        | syntax::AMPERSAND_AMPERSAND_EQUALS_TOKEN,
                    ) => {
                        pending.extend(child(at, "left"));
                        pending.extend(child(at, "right"));
                    }
                    Some(
                        syntax::BAR_BAR_TOKEN
                        | syntax::BAR_BAR_EQUALS_TOKEN
                        | syntax::QUESTION_QUESTION_TOKEN
                        | syntax::QUESTION_QUESTION_EQUALS_TOKEN,
                    ) => {
                        if present_alternatives {
                            pending.extend(child(at, "left"));
                        }
                        pending.extend(child(at, "right"));
                    }
                    Some(syntax::COMMA_TOKEN | syntax::EQUALS_TOKEN) => {
                        pending.extend(child(at, "right"));
                    }
                    _ => {}
                }
            }
            Some(
                syntax::PROPERTY_ACCESS_EXPRESSION
                | syntax::ELEMENT_ACCESS_EXPRESSION
                | syntax::BINDING_ELEMENT,
            ) => {
                found.push(Leaf::Read(at));
            }
            Some(syntax::CALL_EXPRESSION) => {
                if let Some(declaration) = declaration_at(snapshot, at)
                    .filter(|&declaration| is_a_function(walk::kind_of(snapshot, declaration)))
                {
                    if answers_synchronously(snapshot, declaration) {
                        found.push(Leaf::Held(Holder::Answer(declaration)));
                    }
                } else {
                    found.push(Leaf::Held(Holder::Call(at)));
                }
            }
            Some(syntax::IDENTIFIER) => {
                if let Some(symbol) = snapshot.nodes[at.0 as usize].symbol {
                    let symbol = walk::denoted(snapshot, symbol);
                    found.push(Leaf::Held(Holder::Name(symbol)));
                }
            }
            Some(write)
                if present_alternatives
                    && (is_a_function(Some(write))
                        || write == syntax::ARRAY_LITERAL_EXPRESSION) =>
            {
                found.push(Leaf::Value(at));
            }
            _ => {}
        }
    }
    found
}

/// Whether `node` reads a member no declaration names, of a value that is not
/// an array: the form of every read of a record's entry.
fn reads_an_undeclared_member(snapshot: &SemanticSnapshot, node: NodeId) -> bool {
    let declared = match walk::kind_of(snapshot, node) {
        Some(syntax::PROPERTY_ACCESS_EXPRESSION) => walk::child(snapshot, node, "name")
            .is_none_or(|name| snapshot.nodes[name.0 as usize].symbol.is_some()),
        Some(syntax::ELEMENT_ACCESS_EXPRESSION) => false,
        _ => true,
    };
    let array = walk::child(snapshot, node, "expression")
        .and_then(|base| snapshot.node_types.get(&base))
        .and_then(|ty| snapshot.types.get(ty.0 as usize))
        .is_some_and(|record| matches!(record.kind, TypeKind::Array(_) | TypeKind::Tuple(_)));
    !declared && !array
}

/// Whether `node` reads a field the program only promised to write.
fn reads_a_promised_field(snapshot: &SemanticSnapshot, node: NodeId) -> bool {
    walk::child(snapshot, node, "name")
        .or_else(|| walk::child(snapshot, node, "argumentExpression"))
        .and_then(|name| snapshot.nodes[name.0 as usize].symbol)
        .and_then(|symbol| snapshot.symbols.get(symbol.0 as usize))
        .is_some_and(|symbol| {
            symbol
                .declarations
                .iter()
                .any(|&at| super::unset_fields::promises_a_write(snapshot, at))
        })
}

/// Whether the base of the member read `node` can be a record, by its checker
/// type: an enum's or an interface's member in brackets is declared.
fn reads_a_record(snapshot: &SemanticSnapshot, node: NodeId) -> bool {
    let mut pending: Vec<_> = walk::child(snapshot, node, "expression")
        .and_then(|base| snapshot.node_types.get(&base).copied())
        .into_iter()
        .collect();
    let mut seen = FxHashSet::default();
    while let Some(ty) = pending.pop() {
        if !seen.insert(ty) {
            continue;
        }
        // An enum answers its names by number: only a string key makes a record.
        let keyed_by_text = snapshot.index_signatures.get(&ty).is_some_and(|found| {
            found.iter().any(|signature| {
                snapshot
                    .types
                    .get(signature.key.0 as usize)
                    .is_some_and(|key| matches!(key.kind, TypeKind::String))
            })
        });
        if keyed_by_text {
            return true;
        }
        match snapshot.types.get(ty.0 as usize).map(|record| &record.kind) {
            Some(TypeKind::Union(members) | TypeKind::Intersection(members)) => {
                pending.extend(members);
            }
            Some(TypeKind::TypeParameter { constraint, .. }) => pending.extend(constraint),
            // What a copy decides can be one.
            Some(TypeKind::Conditional { .. } | TypeKind::IndexedAccess { .. }) => return true,
            _ => {}
        }
    }
    false
}

fn declaration_at(snapshot: &SemanticSnapshot, call: NodeId) -> Option<NodeId> {
    snapshot.call_targets.get(&call)?.callee
}

fn answers_synchronously(snapshot: &SemanticSnapshot, declaration: NodeId) -> bool {
    let modifiers = walk::child(snapshot, declaration, "modifiers");
    let awaited = modifiers.is_some_and(|list| {
        walk::children(snapshot, list)
            .into_iter()
            .any(|at| walk::kind_of(snapshot, at) == Some(syntax::ASYNC_KEYWORD))
    });
    let generator = walk::child(snapshot, declaration, "asteriskToken").is_some();
    !awaited && !generator
}

fn is_a_function(kind: Option<u16>) -> bool {
    matches!(
        kind,
        Some(
            syntax::FUNCTION_DECLARATION
                | syntax::FUNCTION_EXPRESSION
                | syntax::ARROW_FUNCTION
                | syntax::METHOD_DECLARATION
                | syntax::CONSTRUCTOR
                | syntax::GET_ACCESSOR
                | syntax::SET_ACCESSOR
        )
    )
}

fn named(snapshot: &SemanticSnapshot, at: NodeId) -> Option<Holder> {
    snapshot.nodes[at.0 as usize]
        .symbol
        .map(|symbol| Holder::Name(walk::denoted(snapshot, symbol)))
}

fn plain_name(snapshot: &SemanticSnapshot, at: NodeId) -> Option<Holder> {
    (walk::kind_of(snapshot, at) == Some(syntax::IDENTIFIER))
        .then(|| named(snapshot, at))
        .flatten()
}

fn list(snapshot: &SemanticSnapshot, at: NodeId, name: &str) -> Vec<NodeId> {
    walk::child(snapshot, at, name).map_or_else(Vec::new, |list| walk::children(snapshot, list))
}

fn parameter_name(snapshot: &SemanticSnapshot, parameter: NodeId) -> Option<Holder> {
    walk::child(snapshot, parameter, "name").and_then(|at| plain_name(snapshot, at))
}

fn arguments_to(
    snapshot: &SemanticSnapshot,
    parameters: impl Iterator<Item = NodeId>,
    arguments: &[NodeId],
) -> Vec<(Holder, NodeId)> {
    parameters
        .zip(arguments.iter().copied())
        .take_while(|&(parameter, argument)| {
            walk::kind_of(snapshot, argument) != Some(syntax::SPREAD_ELEMENT)
                && walk::child(snapshot, parameter, "dotDotDotToken").is_none()
        })
        .filter_map(|(parameter, argument)| Some((parameter_name(snapshot, parameter)?, argument)))
        .collect()
}

/// The names, parameters and function results written by this node.
fn stores(snapshot: &SemanticSnapshot, node: NodeId) -> Vec<(Holder, NodeId)> {
    let child = |at, name| walk::child(snapshot, at, name);
    let named = |at| plain_name(snapshot, at);
    let one = |holder: Option<Holder>, value: Option<NodeId>| -> Vec<(Holder, NodeId)> {
        holder.zip(value).into_iter().collect()
    };
    match walk::kind_of(snapshot, node) {
        // `{ t }` reads the member itself.
        Some(syntax::BINDING_ELEMENT) if child(node, "initializer").is_none() => {
            one(child(node, "name").and_then(named), Some(node))
        }
        Some(syntax::VARIABLE_DECLARATION) => one(
            child(node, "name").and_then(named),
            child(node, "initializer"),
        ),
        Some(syntax::BINARY_EXPRESSION) => {
            let operator =
                child(node, "operatorToken").and_then(|token| walk::kind_of(snapshot, token));
            if !matches!(
                operator,
                Some(
                    syntax::EQUALS_TOKEN
                        | syntax::AMPERSAND_AMPERSAND_EQUALS_TOKEN
                        | syntax::BAR_BAR_EQUALS_TOKEN
                        | syntax::QUESTION_QUESTION_EQUALS_TOKEN
                )
            ) {
                return Vec::new();
            }
            one(child(node, "left").and_then(named), child(node, "right"))
        }
        Some(syntax::RETURN_STATEMENT) => {
            let mut at = walk::parent(snapshot, node);
            while let Some(owner) = at
                && !is_a_function(walk::kind_of(snapshot, owner))
            {
                at = walk::parent(snapshot, owner);
            }
            one(at.map(Holder::Answer), child(node, "expression"))
        }
        Some(syntax::ARROW_FUNCTION) => {
            let body = child(node, "body")
                .filter(|&body| walk::kind_of(snapshot, body) != Some(syntax::BLOCK));
            one(Some(Holder::Answer(node)), body)
        }
        Some(syntax::CALL_EXPRESSION | syntax::NEW_EXPRESSION) => declaration_at(snapshot, node)
            .map_or_else(Vec::new, |declaration| {
                let parameters = list(snapshot, declaration, "parameters").into_iter();
                arguments_to(snapshot, parameters, &list(snapshot, node, "arguments"))
            }),
        _ => Vec::new(),
    }
}

#[derive(Default)]
struct Inputs {
    values: FxHashMap<Holder, Vec<NodeId>>,
    callback_values: FxHashMap<Holder, Vec<NodeId>>,
    // Field and default stores identify suppliers of function values.
    suppliers: FxHashMap<Holder, Vec<NodeId>>,
    answers: FxHashMap<Holder, Vec<Holder>>,
}

fn member_name(snapshot: &SemanticSnapshot, read: NodeId) -> Option<Holder> {
    walk::child(snapshot, read, "name")
        .or_else(|| walk::child(snapshot, read, "argumentExpression"))
        .and_then(|at| named(snapshot, at))
        .or_else(|| named(snapshot, read))
}

fn supplier(snapshot: &SemanticSnapshot, node: NodeId) -> Option<(Holder, NodeId)> {
    let child = |name| walk::child(snapshot, node, name);
    match walk::kind_of(snapshot, node)? {
        syntax::PARAMETER | syntax::PROPERTY_DECLARATION | syntax::PROPERTY_ASSIGNMENT => {
            Some((named(snapshot, child("name")?)?, child("initializer")?))
        }
        syntax::SHORTHAND_PROPERTY_ASSIGNMENT => Some((named(snapshot, node)?, child("name")?)),
        syntax::BINARY_EXPRESSION
            if walk::kind_of(snapshot, child("operatorToken")?) == Some(syntax::EQUALS_TOKEN) =>
        {
            let left = child("left")?;
            matches!(
                walk::kind_of(snapshot, left),
                Some(syntax::PROPERTY_ACCESS_EXPRESSION | syntax::ELEMENT_ACCESS_EXPRESSION)
            )
            .then(|| Some((member_name(snapshot, left)?, child("right")?)))
            .flatten()
        }
        _ => None,
    }
}

impl Inputs {
    fn origins(&self, snapshot: &LoweringSnapshot<'_>, value: NodeId) -> Vec<NodeId> {
        let mut values = vec![value];
        let mut seen_values = FxHashSet::default();
        let mut seen_holders = FxHashSet::default();
        let mut found = Vec::new();
        while let Some(value) = values.pop() {
            if !seen_values.insert(value) {
                continue;
            }
            let mut holders = Vec::new();
            for leaf in leaves(snapshot, value, true) {
                match leaf {
                    Leaf::Held(holder) => holders.push(holder),
                    Leaf::Read(read) => holders.extend(member_name(snapshot, read)),
                    Leaf::Value(at) => found.push(at),
                }
            }
            while let Some(holder) = holders.pop() {
                if !seen_holders.insert(holder) {
                    continue;
                }
                values.extend(self.values.get(&holder).into_iter().flatten());
                values.extend(self.callback_values.get(&holder).into_iter().flatten());
                values.extend(self.suppliers.get(&holder).into_iter().flatten());
                holders.extend(self.answers.get(&holder).into_iter().flatten());
                if let Holder::Name(symbol) = holder {
                    found.extend(
                        snapshot.symbols[symbol.0 as usize]
                            .declarations
                            .iter()
                            .filter(|&&at| is_a_function(walk::kind_of(snapshot, at))),
                    );
                }
            }
        }
        found
    }

    fn callback_edges(&mut self, snapshot: &LoweringSnapshot<'_>, calls: &[NodeId]) {
        // A newly connected parameter or result can supply another call.
        let mut connected = FxHashSet::default();
        loop {
            let before = connected.len();
            for &call in calls {
                let Some(value) = walk::child(snapshot, call, "expression") else {
                    continue;
                };
                for body in self.origins(snapshot, value) {
                    let body = snapshot.implementation_of(body);
                    if !matches!(
                        walk::kind_of(snapshot, body),
                        Some(
                            syntax::FUNCTION_DECLARATION
                                | syntax::FUNCTION_EXPRESSION
                                | syntax::ARROW_FUNCTION
                                | syntax::METHOD_DECLARATION
                        )
                    ) || walk::child(snapshot, body, "body").is_none()
                        || !connected.insert((call, body))
                    {
                        continue;
                    }
                    let parameters =
                        list(snapshot, body, "parameters")
                            .into_iter()
                            .filter(|&parameter| {
                                walk::child(snapshot, parameter, "name")
                                    .and_then(|name| walk::text_of(snapshot, name))
                                    != Some("this")
                            });
                    for (to, value) in
                        arguments_to(snapshot, parameters, &list(snapshot, call, "arguments"))
                    {
                        self.callback_values.entry(to).or_default().push(value);
                    }
                    if answers_synchronously(snapshot, body) {
                        self.answers
                            .entry(Holder::Call(call))
                            .or_default()
                            .push(Holder::Answer(body));
                    }
                }
            }
            if connected.len() == before {
                break;
            }
        }
    }

    fn iteration_edges(&mut self, snapshot: &LoweringSnapshot<'_>, call: NodeId) {
        let Some((receiver, element_at)) = array_iteration(snapshot, call) else {
            return;
        };
        let arguments = list(snapshot, call, "arguments");
        let Some(callback) = arguments
            .first()
            .and_then(|&node| walk::through_value_wrappers(snapshot, node))
        else {
            return;
        };
        let parameters = list(snapshot, callback, "parameters");
        if parameters.is_empty() {
            return;
        }
        let elements: Vec<_> = self
            .origins(snapshot, receiver)
            .into_iter()
            .filter(|&at| walk::kind_of(snapshot, at) == Some(syntax::ARRAY_LITERAL_EXPRESSION))
            .flat_map(|at| list(snapshot, at, "elements"))
            .collect();
        if let Some(element) = parameters
            .get(element_at)
            .and_then(|&parameter| parameter_name(snapshot, parameter))
        {
            self.callback_values
                .entry(element)
                .or_default()
                .extend(&elements);
        }
        if element_at == 1
            && let Some(accumulator) = parameter_name(snapshot, parameters[0])
        {
            let incoming = self.callback_values.entry(accumulator).or_default();
            if let Some(&seed) = arguments.get(1) {
                incoming.push(seed);
            } else {
                incoming.extend(elements);
            }
            self.answers
                .entry(accumulator)
                .or_default()
                .push(Holder::Answer(callback));
        }
    }
}

fn array_iteration(snapshot: &SemanticSnapshot, call: NodeId) -> Option<(NodeId, usize)> {
    let access = walk::child(snapshot, call, "expression")?;
    if walk::kind_of(snapshot, access) != Some(syntax::PROPERTY_ACCESS_EXPRESSION) {
        return None;
    }
    let receiver = walk::child(snapshot, access, "expression")?;
    let ty = snapshot.node_types.get(&receiver)?;
    if !matches!(
        snapshot.types.get(ty.0 as usize)?.kind,
        TypeKind::Array(_) | TypeKind::Tuple(_)
    ) {
        return None;
    }
    let member = walk::child(snapshot, access, "name")?;
    let name = walk::text_of(snapshot, member)?;
    let walk = super::iteration_callbacks::iteration_method(name)?;
    Some((receiver, walk.element_parameter()))
}

fn inputs(snapshot: &LoweringSnapshot<'_>, claims: impl Fn(NodeId) -> bool) -> Inputs {
    let mut inputs = Inputs::default();
    let mut calls = Vec::new();
    let mut has_claims = false;
    for at in (0..=u32::MAX)
        .zip(&snapshot.nodes)
        .map(|(at, _)| NodeId(at))
    {
        let kind = walk::kind_of(snapshot, at);
        has_claims |= matches!(
            kind,
            Some(
                syntax::PROPERTY_ACCESS_EXPRESSION
                    | syntax::ELEMENT_ACCESS_EXPRESSION
                    | syntax::BINDING_ELEMENT
            )
        ) && claims(at);
        for (holder, value) in stores(snapshot, at) {
            inputs.values.entry(holder).or_default().push(value);
        }
        if let Some((holder, value)) = supplier(snapshot, at) {
            inputs.suppliers.entry(holder).or_default().push(value);
        }
        if kind == Some(syntax::CALL_EXPRESSION)
            && declaration_at(snapshot, at)
                .is_none_or(|declaration| !is_a_function(walk::kind_of(snapshot, declaration)))
        {
            calls.push(at);
        }
    }
    if has_claims {
        for &call in &calls {
            inputs.iteration_edges(snapshot, call);
        }
        inputs.callback_edges(snapshot, &calls);
    }
    inputs
}

/// Read every holder's sources, through the holders it is given: the reads of
/// a member no declaration names, and those of a member called one of `unset`.
fn sources(snapshot: &LoweringSnapshot<'_>, unset: &FxHashSet<&str>) -> Sources {
    let claims = |read| {
        reads_an_undeclared_member(snapshot, read)
            || !unset.is_empty()
                && walk::child(snapshot, read, "propertyName")
                    .or_else(|| walk::child(snapshot, read, "name"))
                    .and_then(|name| snapshot.nodes[name.0 as usize].text.as_ref())
                    .and_then(|text| text.as_utf8())
                    .is_some_and(|name| unset.contains(name))
    };
    let mut reads: FxHashMap<Holder, FxHashSet<NodeId>> = FxHashMap::default();
    let mut copies: FxHashMap<Holder, Vec<(Holder, bool)>> = FxHashMap::default();
    let inputs = inputs(snapshot, claims);
    let has_callback_inputs = !inputs.callback_values.is_empty() || !inputs.answers.is_empty();
    let mut record_reads = FxHashSet::default();
    for (record_only, stores) in [(false, inputs.values), (true, inputs.callback_values)] {
        for (holder, values) in stores {
            for value in values {
                for leaf in leaves(snapshot, value, false) {
                    match leaf {
                        Leaf::Read(read) if claims(read) => {
                            let record = has_callback_inputs
                                && reads_an_undeclared_member(snapshot, read)
                                && reads_a_record(snapshot, read);
                            if record {
                                record_reads.insert(read);
                            }
                            if record || !record_only {
                                reads.entry(holder).or_default().insert(read);
                            }
                        }
                        Leaf::Held(from) => {
                            copies.entry(from).or_default().push((holder, record_only));
                        }
                        Leaf::Read(_) | Leaf::Value(_) => {}
                    }
                }
            }
        }
    }
    for (holder, from) in inputs.answers {
        for origin in from {
            copies.entry(origin).or_default().push((holder, true));
        }
    }
    let mut pending: Vec<Holder> = reads.keys().copied().collect();
    while let Some(from) = pending.pop() {
        let Some(holders) = copies.get(&from) else {
            continue;
        };
        let given = reads[&from].clone();
        for &(holder, record_only) in holders {
            let held = reads.entry(holder).or_default();
            let before = held.len();
            held.extend(
                given
                    .iter()
                    .filter(|&&read| !record_only || record_reads.contains(&read)),
            );
            if held.len() > before {
                pending.push(holder);
            }
        }
    }
    reads
        .into_iter()
        .map(|(holder, reads)| (holder, reads.into_iter().collect()))
        .collect()
}

/// Whether `condition` tests a `const` for truth that may hold a missing
/// entry, or a field that may be unset. The checker types `!cell` as `false` where `cell` is an object, and
/// that literal is then the claim over again, not a proof.
pub(super) fn denies_a_missing_entry(snapshot: &SemanticSnapshot, condition: NodeId) -> bool {
    let mut negated = Vec::new();
    let mut pending = vec![condition];
    while let Some(at) = pending.pop() {
        if walk::kind_of(snapshot, at) == Some(syntax::PREFIX_UNARY_EXPRESSION)
            && let Some(NodeData::Children { small, .. }) =
                snapshot.nodes.get(at.0 as usize).map(|node| &node.data)
            && small & syntax::prefix_operator::MASK == syntax::prefix_operator::EXCLAMATION
        {
            negated.extend(walk::child(snapshot, at, "operand"));
        }
        pending.extend(walk::children(snapshot, at));
    }
    let mut seen = FxHashSet::default();
    while let Some(at) = negated.pop() {
        for leaf in leaves(snapshot, at, false) {
            match leaf {
                Leaf::Read(read)
                    if reads_an_undeclared_member(snapshot, read)
                        && reads_a_record(snapshot, read)
                        || reads_a_promised_field(snapshot, read) =>
                {
                    return true;
                }
                Leaf::Held(holder) if seen.insert(holder) => {
                    negated.extend(given(snapshot, holder));
                }
                Leaf::Read(_) | Leaf::Held(_) | Leaf::Value(_) => {}
            }
        }
    }
    false
}

/// The values a `const` is initialized with, or a function returns.
fn given(snapshot: &SemanticSnapshot, holder: Holder) -> Vec<NodeId> {
    match holder {
        Holder::Name(symbol) => snapshot
            .symbols
            .get(symbol.0 as usize)
            .map_or(&[][..], |symbol| &symbol.declarations)
            .iter()
            .filter(|&&at| walk::kind_of(snapshot, at) == Some(syntax::VARIABLE_DECLARATION))
            .filter_map(|&at| walk::child(snapshot, at, "initializer"))
            .collect(),
        Holder::Answer(declaration) => {
            let mut found = Vec::new();
            let mut pending = vec![declaration];
            while let Some(at) = pending.pop() {
                if at != declaration && is_a_function(walk::kind_of(snapshot, at)) {
                    continue;
                }
                found.extend(
                    stores(snapshot, at)
                        .into_iter()
                        .filter(|&(to, _)| to == holder)
                        .map(|(_, value)| value),
                );
                pending.extend(walk::children(snapshot, at));
            }
            found
        }
        Holder::Call(_) => Vec::new(),
    }
}

impl FuncBuilder<'_> {
    /// An unwritten record entry put straight into a literal. The literal's
    /// slot must admit the lookup's undefined, even with unchecked indexing.
    pub(super) fn missing_literal_entry(&self, node: NodeId) -> bool {
        self.operand_parent(node).is_some_and(|parent| {
            matches!(
                self.kind_of(parent),
                Some(syntax::PROPERTY_ASSIGNMENT | syntax::ARRAY_LITERAL_EXPRESSION)
            )
        }) && self.reads_an_entry(node)
            && self
                .snapshot
                .node_types
                .get(&node)
                .is_some_and(|&ty| !self.parts_of(ty).undefined)
    }

    /// Whether `node` reads, at a reference type that does not admit
    /// `undefined`, an entry of a string record -- `rec[k]`, or `rec.k` where
    /// the type declares no `k` -- or a field that can be unset.
    pub(super) fn reads_a_claimed_entry(&self, node: NodeId) -> bool {
        (self.reads_an_entry(node) || self.reads_an_unset_member(node))
            && self.claims_a_present_reference(node)
    }

    fn claims_a_present_reference(&self, node: NodeId) -> bool {
        let Some(&ty) = self.snapshot.node_types.get(&node) else {
            return false;
        };
        let reference = match self.type_of(node) {
            Some(HirType::Managed(_)) => true,
            // A union of references. What admits anything admits absence.
            Some(HirType::Erased) => matches!(
                self.snapshot
                    .types
                    .get(ty.0 as usize)
                    .map(|record| &record.kind),
                Some(TypeKind::Union(_))
            ),
            _ => false,
        };
        reference && !self.parts_of(ty).undefined
    }

    fn reads_an_entry(&self, node: NodeId) -> bool {
        reads_an_undeclared_member(self.snapshot, node)
            && walk::child(self.snapshot, node, "expression")
                .and_then(|base| self.type_of(base))
                .is_some_and(|ty| property_keys::string_record_type(&ty))
    }

    /// Whether the value of `node`, whose type admits no absence, can be the
    /// `undefined` a missing key reads as.
    pub(super) fn may_be_a_missing_entry(&self, node: NodeId) -> bool {
        self.has_entry_source(node, |read| self.reads_a_claimed_entry(read))
    }

    /// Whether this value can carry the absence of an unwritten record key.
    pub(super) fn may_be_a_missing_record_entry(&self, node: NodeId) -> bool {
        self.has_entry_source(node, |read| {
            self.reads_an_entry(read) && self.claims_a_present_reference(read)
        })
    }

    fn has_entry_source(&self, node: NodeId, claims: impl Fn(NodeId) -> bool) -> bool {
        leaves(self.snapshot, node, false)
            .into_iter()
            .any(|leaf| match leaf {
                Leaf::Read(read) => claims(read),
                Leaf::Held(holder) => self
                    .snapshot
                    .missing_entries(|| sources(self.snapshot, &self.unset_names()))
                    .get(&holder)
                    .is_some_and(|reads| reads.iter().copied().any(&claims)),
                Leaf::Value(_) => false,
            })
    }

    /// Whether `node` is an entry or a field whose type admits `null`, so that
    /// one null pointer cannot say which absence it is.
    pub(super) fn reads_a_nullable_entry(&self, node: NodeId) -> bool {
        (self.reads_an_entry(node) || self.reads_an_unset_member(node))
            && self.reads_a_claimed_entry(node)
            && self
                .snapshot
                .node_types
                .get(&node)
                .is_some_and(|&ty| self.parts_of(ty).null)
    }
}
