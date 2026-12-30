//! Clang identities for the C helper effect guards.
//!
//! One pass over clang's AST dump gives two things the guards use. The first
//! is the call graph that the raise guard walks. The second is the writes into
//! runtime objects that the reads-only guard walks. A write is a store through
//! a pointer to an `Nts` struct: an assignment, a compound assignment, or `++`
//! or `--` whose left side is `p->field`. A cast that drops `const` from such a
//! pointer is a second signal, because that is how a reader writes the object
//! it was lent.

use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(super) struct Graph {
    pub(super) edges: BTreeMap<String, BTreeSet<String>>,
    pub(super) indirect: BTreeSet<(String, String)>,
    /// Functions with a body in some parsed translation unit.
    pub(super) defined: BTreeSet<String>,
    /// Each function's own stores into runtime objects, before any call is
    /// followed.
    pub(super) stores: BTreeMap<String, Writes>,
    /// Functions that cast `const` away from a runtime object's pointer, and
    /// the pointer types they cast to.
    pub(super) const_casts: BTreeMap<String, BTreeSet<String>>,
    pub(super) calls: Vec<DirectCall>,
    pub(super) references: BTreeMap<(String, String), usize>,
}

/// Where a function writes runtime objects, and one reason for each place.
#[derive(Clone, Default, Debug)]
pub(super) struct Writes {
    /// Storage the caller cannot rule out: a global, a cast-away `const`, an
    /// object reached through another, or one reached by a call.
    pub(super) anywhere: Option<String>,
    /// The objects its parameters point to, by parameter index.
    pub(super) through: BTreeMap<usize, String>,
}

impl Writes {
    pub(super) fn any(&self) -> bool {
        self.anywhere.is_some() || !self.through.is_empty()
    }

    fn reason(&self) -> &str {
        self.anywhere
            .as_deref()
            .or_else(|| self.through.values().next().map(String::as_str))
            .unwrap_or("")
    }
}

/// What a direct call passes in one argument position, as far as a write
/// through that parameter is concerned.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Argument {
    /// `&local`: a local variable of the caller's own frame.
    LocalAddress,
    /// The caller's own parameter, passed on.
    Parameter(usize),
    Other,
}

pub(super) struct DirectCall {
    caller: String,
    callee: String,
    arguments: Vec<Argument>,
}

struct Call {
    owner: String,
    depth: usize,
    child: Option<usize>,
    complete: bool,
    target: Option<String>,
    direct: bool,
    arguments: Vec<Argument>,
    /// The argument being classified: the depth its next node must have,
    /// and whether an `&` was seen.
    argument: Option<(usize, bool)>,
}

impl Call {
    fn observe(&mut self, depth: usize, node: &str, frame: &Frame) {
        let child = *self.child.get_or_insert(depth);
        if depth == child && self.target.is_some() {
            self.complete = true;
            self.arguments.push(Argument::Other);
            self.argument = Some((depth, false));
        }
        if self.complete {
            self.classify(depth, node, frame);
            return;
        }
        if self.target.is_some() {
            return;
        }
        if node.starts_with("DeclRefExpr ") {
            // A typedef adds a quoted canonical type before the declaration.
            let mut fields = node.split('\'').skip(2);
            let mut declaration = fields.next();
            if declaration == Some(":") {
                fields.next();
                declaration = fields.next();
            }
            self.direct = declaration.is_some_and(|field| field.contains(" Function "));
            self.target = fields.next().map(str::to_owned);
        } else if node.starts_with("MemberExpr ") {
            self.target = node.split_whitespace().rev().nth(1).map(|member| {
                member
                    .trim_start_matches("->")
                    .trim_start_matches('.')
                    .into()
            });
        } else if !transparent(node) && !node.starts_with("ArraySubscriptExpr ") {
            self.target = Some(format!(
                "unclassified {}",
                node.split_whitespace().next().unwrap_or("node")
            ));
        }
    }

    /// Follows the argument's first-child chain through casts and an `&`
    /// to the declaration it names.
    fn classify(&mut self, depth: usize, node: &str, frame: &Frame) {
        let Some((expected, address)) = self.argument.take() else {
            return;
        };
        if depth != expected {
            return;
        }
        if transparent(node) {
            self.argument = Some((depth + 2, address));
            return;
        }
        if !address && node.starts_with("UnaryOperator ") && node.contains(" prefix '&'") {
            self.argument = Some((depth + 2, true));
            return;
        }
        let named = if address {
            reference(node, " Var ")
                .filter(|declaration| frame.locals.contains(*declaration))
                .map(|_| Argument::LocalAddress)
        } else {
            reference(node, " ParmVar ")
                .and_then(|declaration| frame.parameters.get(declaration))
                .map(|&index| Argument::Parameter(index))
        };
        if let (Some(argument), Some(last)) = (named, self.arguments.last_mut()) {
            *last = argument;
        }
    }

    fn finish(self, graph: &mut Graph) {
        if self.direct {
            graph.calls.push(DirectCall {
                caller: self.owner,
                callee: self.target.unwrap_or_default(),
                arguments: self.arguments,
            });
        } else {
            graph.indirect.insert((
                self.owner,
                self.target.unwrap_or_else(|| "missing callee".into()),
            ));
        }
    }
}

/// A store's left side, followed from the store to the pointer it writes
/// through.
struct Store {
    expected: usize,
    stage: Stage,
}

enum Stage {
    /// Through parentheses, conversions and subscripts to a `->` member.
    Target,
    /// The member's base, whose type says whether it is a runtime object.
    Base { field: String },
    /// Through conversions to the declaration the base names.
    Root { written: String },
}

/// The function being read: its parameters by declaration and its locals.
#[derive(Default)]
struct Frame {
    parameters: BTreeMap<String, usize>,
    locals: BTreeSet<String>,
}

impl Frame {
    /// Records a parameter or a local declaration; true at the function's
    /// body, which makes it a definition.
    fn declare(&mut self, depth: usize, node: &str) -> bool {
        if depth == 4
            && node.starts_with("ParmVarDecl ")
            && let Some(declaration) = address(node)
        {
            let index = self.parameters.len();
            self.parameters.insert(declaration.into(), index);
        }
        if node.starts_with("VarDecl ")
            && !node.contains(" static ")
            && !node.contains(" extern ")
            && let Some(declaration) = address(node)
        {
            self.locals.insert(declaration.into());
        }
        depth == 4 && node.starts_with("CompoundStmt ")
    }
}

fn transparent(node: &str) -> bool {
    ["ImplicitCastExpr ", "CStyleCastExpr ", "ParenExpr "]
        .iter()
        .any(|kind| node.starts_with(kind))
}

/// The declaration a reference of this kind names, by its address.
fn reference<'a>(node: &'a str, kind: &str) -> Option<&'a str> {
    let (_, rest) = node.split_once(kind)?;
    rest.split_whitespace().next()
}

/// The node's own address, its second field.
fn address(node: &str) -> Option<&str> {
    node.split_whitespace().nth(1)
}

/// The type clang prints after a node's source range.
fn node_type(node: &str) -> Option<&str> {
    node.split_once("> '")?.1.split('\'').next()
}

/// A pointer to a runtime struct, writable through: `NtsString *`.
fn runtime_pointer(written: &str) -> bool {
    let name = written.strip_prefix("struct ").unwrap_or(written);
    name.strip_suffix(" *").is_some_and(|name| {
        name.starts_with("Nts") && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

fn is_store(node: &str) -> bool {
    (node.starts_with("BinaryOperator ") && node.ends_with("'='"))
        || node.starts_with("CompoundAssignOperator ")
        || (node.starts_with("UnaryOperator ")
            && (node.contains(" '++'") || node.contains(" '--'")))
}

impl Store {
    /// The next node of the left side's chain; true when the store is done.
    fn observe(
        &mut self,
        depth: usize,
        node: &str,
        owner: &str,
        frame: &Frame,
        graph: &mut Graph,
    ) -> bool {
        if depth != self.expected {
            self.flush(owner, graph);
            return true;
        }
        self.expected = depth + 2;
        match &self.stage {
            Stage::Target => {
                if !node.starts_with("MemberExpr ") {
                    return !(transparent(node) || node.starts_with("ArraySubscriptExpr "));
                }
                // `p->inner.field` writes `*p` as much as `p->field` does.
                let Some((_, member)) = node.split_once(" ->") else {
                    return false;
                };
                let field = member
                    .split_whitespace()
                    .next()
                    .unwrap_or("field")
                    .to_owned();
                self.stage = Stage::Base { field };
                false
            }
            Stage::Base { field } => {
                let Some(base) = node_type(node).filter(|base| runtime_pointer(base)) else {
                    return true;
                };
                let written = format!("{}->{field}", base.trim_end_matches(" *"));
                self.stage = Stage::Root { written };
                self.root(node, owner, frame, graph)
            }
            Stage::Root { .. } => self.root(node, owner, frame, graph),
        }
    }

    /// A left side whose chain ended at a runtime object's pointer before
    /// naming what it came from writes anywhere.
    fn flush(&self, owner: &str, graph: &mut Graph) {
        if let Stage::Root { written } = &self.stage {
            graph.store(owner, None, written);
        }
    }

    fn root(&mut self, node: &str, owner: &str, frame: &Frame, graph: &mut Graph) -> bool {
        let Stage::Root { written } = &self.stage else {
            return true;
        };
        if node.starts_with("ImplicitCastExpr ") || node.starts_with("ParenExpr ") {
            return false;
        }
        let parameter = node
            .starts_with("DeclRefExpr ")
            .then(|| reference(node, " ParmVar "))
            .flatten()
            .and_then(|declaration| frame.parameters.get(declaration))
            .copied();
        graph.store(owner, parameter, written);
        true
    }
}

impl Graph {
    /// One translation unit's dump.
    pub(super) fn of(ast: &str) -> Self {
        let mut graph = Self::default();
        graph.add(ast);
        graph
    }

    /// Another translation unit's dump, into the same graph. A static
    /// function two units both define is one node, with both bodies' edges.
    /// That can only make the graph larger.
    ///
    /// Taking a function's address also adds a direct edge. That
    /// overapproximates direct calls and keeps callbacks' references in the
    /// same closure.
    pub(super) fn add(&mut self, ast: &str) {
        let mut owner: Option<String> = None;
        let mut frame = Frame::default();
        let mut calls = Vec::<Call>::new();
        let mut stores = Vec::<Store>::new();
        let mut cast: Option<(String, usize)> = None;
        for line in ast.lines() {
            let Some(depth) = line.find(|c: char| c.is_ascii_alphabetic()) else {
                continue;
            };
            let node = &line[depth..];
            while calls.last().is_some_and(|call| depth <= call.depth) {
                calls.pop().expect("call being completed").finish(self);
            }
            if depth == 2 {
                if let Some(name) = &owner {
                    for store in stores.drain(..) {
                        store.flush(name, self);
                    }
                }
                owner = node
                    .starts_with("FunctionDecl ")
                    .then(|| {
                        node.split(" '")
                            .next()
                            .and_then(|line| line.split_whitespace().last())
                            .map(str::to_owned)
                    })
                    .flatten();
                frame = Frame::default();
                cast = None;
                continue;
            }
            let Some(name) = owner.clone() else { continue };
            if frame.declare(depth, node) {
                self.defined.insert(name.clone());
            }
            stores.retain_mut(|store| !store.observe(depth, node, &name, &frame, self));
            if is_store(node) {
                stores.push(Store {
                    expected: depth + 2,
                    stage: Stage::Target,
                });
            }
            self.cast(&mut cast, depth, node, &name);
            if let Some(call) = calls.last_mut() {
                call.observe(depth, node, &frame);
            }
            self.reference(&name, node);
            if node.starts_with("CallExpr ") {
                calls.push(Call {
                    owner: name.clone(),
                    depth,
                    child: None,
                    complete: false,
                    target: None,
                    direct: false,
                    arguments: Vec::new(),
                    argument: None,
                });
            }
        }
        for call in calls {
            call.finish(self);
        }
        if let Some(name) = &owner {
            for store in stores {
                store.flush(name, self);
            }
        }
    }

    /// A cast that drops `const` from a runtime object's pointer: the cast
    /// names the type it makes, and its operand, the next node, the type it
    /// came from.
    fn cast(
        &mut self,
        pending: &mut Option<(String, usize)>,
        depth: usize,
        node: &str,
        owner: &str,
    ) {
        if let Some((written, expected)) = pending.take()
            && depth == expected
            && node_type(node).is_some_and(|from| from.starts_with("const "))
        {
            self.const_casts
                .entry(owner.into())
                .or_default()
                .insert(written);
        }
        if node.starts_with("CStyleCastExpr ")
            && node.ends_with("<NoOp>")
            && let Some(written) = node_type(node).filter(|written| runtime_pointer(written))
        {
            *pending = Some((written.to_owned(), depth + 2));
        }
    }

    /// A function named in `owner`'s body: called, or its address taken.
    fn reference(&mut self, owner: &str, node: &str) {
        if node.starts_with("DeclRefExpr ")
            && let Some((_, reference)) = node.split_once(" Function ")
            && let Some(callee) = reference.split('\'').nth(1)
        {
            self.edges
                .entry(owner.into())
                .or_default()
                .insert(callee.into());
            *self
                .references
                .entry((owner.into(), callee.into()))
                .or_default() += 1;
        }
    }

    fn store(&mut self, owner: &str, parameter: Option<usize>, written: &str) {
        let writes = self.stores.entry(owner.into()).or_default();
        let reason = format!("stores {written}");
        match parameter {
            Some(index) => {
                writes.through.entry(index).or_insert(reason);
            }
            None => {
                writes.anywhere.get_or_insert(reason);
            }
        }
    }

    /// One reverse closure, rather than walking the whole graph per helper.
    pub(super) fn reaching<'a>(
        &self,
        roots: impl IntoIterator<Item = &'a str>,
    ) -> BTreeSet<String> {
        let mut reverse = BTreeMap::<&str, Vec<&str>>::new();
        for (caller, callees) in &self.edges {
            for callee in callees {
                reverse.entry(callee).or_default().push(caller);
            }
        }
        let mut seen = BTreeSet::new();
        let mut pending: Vec<_> = roots.into_iter().collect();
        while let Some(name) = pending.pop() {
            if seen.insert(name.to_owned())
                && let Some(callers) = reverse.get(name)
            {
                pending.extend(callers.iter().copied());
            }
        }
        seen
    }

    /// What every function writes once its calls are followed, to a fixed
    /// point. A cast-away `const` writes anywhere. A callee that writes
    /// anywhere makes its caller do so too. A callee that writes through a
    /// parameter writes through the caller's parameter when the caller passes
    /// one on, and writes nothing the caller's own callers can see when the
    /// caller passes the address of its own local. Passed anything else, or
    /// with its address taken, it writes anywhere.
    pub(super) fn writes(&self) -> BTreeMap<String, Writes> {
        let mut writes = self.stores.clone();
        for (name, casts) in &self.const_casts {
            let cast = casts.iter().next().map_or_else(String::new, String::clone);
            writes
                .entry(name.clone())
                .or_default()
                .anywhere
                .get_or_insert_with(|| format!("casts const away to {cast}"));
        }
        let mut direct = BTreeMap::<(&str, &str), usize>::new();
        for call in &self.calls {
            *direct.entry((&call.caller, &call.callee)).or_default() += 1;
        }
        loop {
            let mut changed = false;
            for (caller, callees) in &self.edges {
                for callee in callees {
                    let Some(effect) = writes.get(callee) else {
                        continue;
                    };
                    let taken = self
                        .references
                        .get(&(caller.clone(), callee.clone()))
                        .is_some_and(|&count| {
                            count
                                > direct
                                    .get(&(caller.as_str(), callee.as_str()))
                                    .copied()
                                    .unwrap_or(0)
                        });
                    let reason = if effect.anywhere.is_some() {
                        Some(format!("calls {callee}"))
                    } else if taken && !effect.through.is_empty() {
                        Some(format!("takes the address of {callee}"))
                    } else {
                        None
                    };
                    if let Some(reason) = reason {
                        let entry = writes.entry(caller.clone()).or_default();
                        if entry.anywhere.is_none() {
                            entry.anywhere = Some(reason);
                            changed = true;
                        }
                    }
                }
            }
            for call in &self.calls {
                let Some(effect) = writes.get(&call.callee) else {
                    continue;
                };
                let through: Vec<usize> = effect.through.keys().copied().collect();
                for index in through {
                    let argument = call
                        .arguments
                        .get(index)
                        .copied()
                        .unwrap_or(Argument::Other);
                    let entry = writes.entry(call.caller.clone()).or_default();
                    match argument {
                        Argument::LocalAddress => {}
                        Argument::Parameter(own) => {
                            if let std::collections::btree_map::Entry::Vacant(vacant) =
                                entry.through.entry(own)
                            {
                                vacant.insert(format!("calls {}", call.callee));
                                changed = true;
                            }
                        }
                        Argument::Other => {
                            if entry.anywhere.is_none() {
                                entry.anywhere = Some(format!("calls {}", call.callee));
                                changed = true;
                            }
                        }
                    }
                }
            }
            if !changed {
                return writes;
            }
        }
    }

    /// The chain of reasons from `name` to the store or cast it reaches.
    pub(super) fn explain(writes: &BTreeMap<String, Writes>, name: &str) -> String {
        let mut path = vec![name.to_owned()];
        let mut current = name.to_owned();
        while let Some(effect) = writes.get(&current) {
            let reason = effect.reason();
            match reason.strip_prefix("calls ") {
                Some(callee) if !path.iter().any(|step| step == callee) => {
                    path.push(callee.to_owned());
                    current = callee.to_owned();
                }
                _ => {
                    path.push(reason.to_owned());
                    break;
                }
            }
        }
        path.join(" -> ")
    }
}
