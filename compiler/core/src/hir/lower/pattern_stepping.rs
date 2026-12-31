//! An array pattern over a source that is stepped rather than indexed.
//!
//! `const [a, b = f(), ...rest] = source` asks `source` for its iterator, steps
//! it once per element -- a hole included -- and closes it when the pattern
//! ends before the iterator does. An array whose representation the types prove
//! never comes here: its steps have no effect anything can observe, so each
//! element is a read by position ([`FuncBuilder::bind_pattern`]).
//!
//! **What arrived is asked once, before the first step** ([`Arrived`]). A value
//! whose type says nothing is an array, a view, a string, a table, a generator
//! or nothing iterable, and its tag and class say which. The answer is a number
//! the steps branch on, so each element's default, nested pattern and target is
//! lowered once whatever the source is.
//!
//! The order is the language's: an element's target is evaluated, then the
//! iterator is stepped, then the element's default runs, then the value is
//! stored; only then does the next element begin. Once a step has answered
//! `done` nothing steps again, and every later element is `undefined`.

use nts_semantic_schema::{NodeId, TypeId, TypeKind, syntax};

use super::{
    Absent, BinOp, BlockId, Branch, ClassTest, Diagnostic, Exit, FuncBuilder, HirType, ManagedType,
    Native, OpKind, Origin, PatternScope, Place, Step, Terminator, UnOp, ValueId, absent_of_result,
    binding_element_parts, claimed_reads, iterable_walks::Walk,
};
use crate::hir::tags;
use rustc_hash::FxHashSet;

const KIND: HirType = HirType::Int {
    bits: 32,
    signed: true,
};
/// What [`Arrived::kind`] holds: an array read by position to its length, a
/// typed array read by position until nothing is there, and from
/// [`GENERATORS`] on, a position in [`Arrived::generators`].
const ARRAY: i32 = 0;
const VIEW: i32 = 1;
const GENERATORS: i32 = 2;

/// Where a pattern's elements go.
#[derive(Clone, Copy)]
pub(super) enum Into {
    /// `const [a] = v`: names the pattern declares.
    Names(PatternScope),
    /// `[a] = v`: places that exist.
    Places,
}

/// The iterable a pattern steps, once it is known which it is.
#[derive(Clone)]
pub(super) struct Arrived {
    /// The pattern, for the origin of what a close emits.
    at: NodeId,
    /// The value stepped: what arrived, or the array the elements of a string,
    /// a table or a tuple were collected into. Erased, unless its own type said
    /// what it is.
    value: ValueId,
    /// Which it is, where that was asked. `None` for a value whose type is a
    /// generator's: `generators` holds that type alone, and nothing asks.
    kind: Option<ValueId>,
    generators: Vec<TypeId>,
}

/// One element of an array pattern, a binding's or an assignment's.
enum Element {
    Hole,
    Rest(NodeId),
    One {
        target: NodeId,
        default: Option<NodeId>,
    },
}

/// The parameters written as an array pattern, with no type of their own, that
/// some call hands more than an array.
///
/// `function f([a, b]) {}` has the type its pattern implies, `[any, any]`, and
/// `function f([...xs]) {}` an `Iterable<any>`: neither says what a caller may
/// pass, which is any iterable. A parameter every call hands an array keeps that
/// type and reads it by position. One a call hands a generator, a table, a
/// string or a value of no known type is erased, here and at every call
/// (`parameter_representation`), and [`FuncBuilder::step_an_arrival`] steps what
/// came. A rest over an `Iterable` has no representation that is an array, so it
/// is always one of these.
pub(super) fn stepped_parameters(probe: &FuncBuilder<'_>) -> FxHashSet<NodeId> {
    let nodes = || (0..probe.snapshot.nodes.len()).filter_map(|at| u32::try_from(at).ok());
    let implied: FxHashSet<NodeId> = nodes()
        .map(NodeId)
        .filter(|parameter| implies_its_type(probe, *parameter))
        .collect();
    let mut stepped = FxHashSet::default();
    if implied.is_empty() {
        return stepped;
    }
    // The checker's type, since `[null]` is an array whose element has no
    // representation of its own.
    let an_array = |node: NodeId| {
        matches!(
            probe.type_of(node),
            Some(HirType::Managed(ManagedType::Array(_)))
        ) || probe
            .snapshot
            .node_types
            .get(&node)
            .and_then(|ty| probe.snapshot.types.get(ty.0 as usize))
            .is_some_and(|record| matches!(record.kind, TypeKind::Array(_) | TypeKind::Tuple(_)))
    };
    stepped.extend(implied.iter().copied().filter(|parameter| {
        the_pattern_of(probe, *parameter).is_some_and(|pattern| !an_array(pattern))
    }));
    for call in nodes().map(NodeId) {
        let Some(site) = probe.invocation(call) else {
            continue;
        };
        for (at, argument) in site.arguments(probe).into_iter().enumerate() {
            if probe.kind_of(argument) == Some(syntax::SPREAD_ELEMENT) {
                break;
            }
            if let Some((parameter, _)) = probe.declared_parameter(call, at)
                && implied.contains(&parameter)
                && !an_array(argument)
            {
                stepped.insert(parameter);
            }
        }
    }
    stepped
}

/// The array pattern `parameter` is written as.
fn the_pattern_of(probe: &FuncBuilder<'_>, parameter: NodeId) -> Option<NodeId> {
    probe
        .children(parameter)
        .into_iter()
        .find(|child| probe.kind_of(*child) == Some(syntax::ARRAY_BINDING_PATTERN))
}

/// Whether nothing but its own pattern gives `parameter` its type: it has no
/// annotation, no default and no `...`, and its function is not written where
/// something else types it, as a callback is.
fn implies_its_type(probe: &FuncBuilder<'_>, parameter: NodeId) -> bool {
    if probe.kind_of(parameter) != Some(syntax::PARAMETER)
        || the_pattern_of(probe, parameter).is_none()
        || probe.annotated(parameter)
        || probe.default_of(parameter).is_some()
        || probe
            .children(parameter)
            .iter()
            .any(|child| probe.kind_of(*child) == Some(syntax::DOT_DOT_DOT_TOKEN))
    {
        return false;
    }
    let Some(function) = probe.syntactic_parent(parameter) else {
        return false;
    };
    if !matches!(
        probe.kind_of(function),
        Some(syntax::ARROW_FUNCTION | syntax::FUNCTION_EXPRESSION)
    ) {
        return true;
    }
    let mut node = function;
    loop {
        let Some(parent) = probe.syntactic_parent(node) else {
            return false;
        };
        return match probe.kind_of(parent) {
            Some(syntax::PARENTHESIZED_EXPRESSION) => {
                node = parent;
                continue;
            }
            Some(syntax::VARIABLE_DECLARATION) => !probe.annotated(parent),
            Some(syntax::BINARY_EXPRESSION) => {
                probe.children(parent).last() == Some(&node) && super::in_javascript(probe, parent)
            }
            // `(([a]) => a)(xs)`: called where it is written.
            Some(syntax::CALL_EXPRESSION) => probe
                .invocation(parent)
                .is_some_and(|site| site.callee == node),
            _ => false,
        };
    }
}

/// Whether `pattern` is an array pattern [`FuncBuilder::step_an_arrival`] may
/// lower: one over a value whose type says nothing. Asked before anything is
/// lowered, by the analyses that have to know what the steps and the closes
/// reach, so it answers yes wherever the lowering might.
pub(super) fn steps_an_arrival(probe: &FuncBuilder<'_>, pattern: NodeId) -> bool {
    if !matches!(
        probe.kind_of(pattern),
        Some(syntax::ARRAY_BINDING_PATTERN | syntax::ARRAY_LITERAL_EXPRESSION)
    ) {
        return false;
    }
    let keeps = std::cell::OnceCell::new();
    let erased = |node: NodeId| match probe.type_of(node) {
        Some(HirType::Erased) => true,
        Some(ty) => {
            probe.is_a_synchronous_generator(&ty)
                && *keeps.get_or_init(|| keeps_what_it_steps(probe, pattern))
        }
        None => false,
    };
    let Some(parent) = probe.syntactic_parent(pattern) else {
        return false;
    };
    match probe.kind_of(parent) {
        Some(syntax::PARAMETER) => {
            erased(pattern)
                || probe.stepped_parameters.contains(&parent)
                || probe.default_of(parent).is_some_and(erased)
        }
        Some(syntax::VARIABLE_DECLARATION) => {
            erased(pattern)
                || probe
                    .children(parent)
                    .last()
                    .is_some_and(|initializer| *initializer != pattern && erased(*initializer))
        }
        // An element of a pattern that is itself stepped is read out erased.
        Some(syntax::BINDING_ELEMENT) => {
            erased(pattern)
                || probe
                    .syntactic_parent(parent)
                    .is_some_and(|outer| steps_an_arrival(probe, outer))
        }
        Some(syntax::ARRAY_LITERAL_EXPRESSION | syntax::SPREAD_ELEMENT) => {
            steps_an_arrival(probe, parent)
        }
        Some(syntax::BINARY_EXPRESSION) if probe.written_target(parent) == Some(pattern) => {
            probe
                .children(parent)
                .last()
                .is_some_and(|assigned| erased(*assigned))
                || steps_an_arrival(probe, parent)
        }
        _ => false,
    }
}

/// Whether `pattern` keeps an element of a generator it steps: it names one, or
/// its rest has no array type of its own to collect into. A pattern of holes,
/// and a rest that says what it holds, are the generator's own walk
/// ([`FuncBuilder::bind_array_pattern_by_stepping`]).
pub(super) fn keeps_what_it_steps(probe: &FuncBuilder<'_>, pattern: NodeId) -> bool {
    probe
        .children(pattern)
        .into_iter()
        .any(|element| match probe.stepped_element(element) {
            Ok(Element::Hole) => false,
            Ok(Element::Rest(target)) => {
                probe.kind_of(element) == Some(syntax::SPREAD_ELEMENT)
                    || !matches!(
                        probe.type_of(target),
                        Some(HirType::Managed(ManagedType::Array(_)))
                    )
            }
            Ok(Element::One { .. }) | Err(_) => true,
        })
}

/// Whether `element` of an object pattern names an array's element, by its
/// index: `{ 0: first }`.
pub(super) fn names_an_index(probe: &FuncBuilder<'_>, element: NodeId) -> bool {
    probe
        .syntactic_parent(element)
        .is_some_and(|pattern| probe.kind_of(pattern) == Some(syntax::OBJECT_BINDING_PATTERN))
        && binding_element_parts(probe, element).is_some_and(|(property, _, _)| {
            probe
                .property_key(property)
                .is_some_and(|key| index_of_key(&key).is_some())
        })
}

/// The array index `key` is, written as an index is.
pub(super) fn index_of_key(key: &super::PropertyKey) -> Option<u32> {
    let name = key.public_name()?;
    name.parse::<u32>().ok().filter(|at| at.to_string() == name)
}

/// The tuples the program writes, whose elements are the fields of a layout
/// rather than the slots of an array: what a tuple of unknown type can be.
pub(super) fn written_tuples(probe: &FuncBuilder<'_>) -> Vec<TypeId> {
    let mut tuples: Vec<TypeId> = (0..probe.snapshot.nodes.len())
        .filter_map(|at| u32::try_from(at).ok().map(NodeId))
        .filter(|node| probe.kind_of(*node) == Some(syntax::ARRAY_LITERAL_EXPRESSION))
        .filter_map(|node| match probe.type_of(node) {
            Some(HirType::Managed(ManagedType::Object(ty))) => Some(ty),
            _ => None,
        })
        .collect();
    tuples.sort_unstable_by_key(|ty| ty.0);
    tuples.dedup();
    tuples
}

/// What runs between two steps of `pattern`: each element's default, nested
/// pattern and target, where it is more than a name to store into. A throw out
/// of one closes the iterator.
pub(super) fn code_between_steps(probe: &FuncBuilder<'_>, pattern: NodeId) -> Vec<NodeId> {
    probe
        .children(pattern)
        .into_iter()
        .filter(|element| match probe.kind_of(*element) {
            Some(syntax::OMITTED_EXPRESSION | syntax::IDENTIFIER) => false,
            Some(syntax::BINDING_ELEMENT) => probe.children(*element).iter().any(|part| {
                !matches!(
                    probe.kind_of(*part),
                    Some(syntax::IDENTIFIER | syntax::DOT_DOT_DOT_TOKEN)
                ) && !is_inert(probe, *part)
            }),
            _ => true,
        })
        .collect()
}

/// Whether evaluating `node` runs nothing: a literal, or a function's value.
fn is_inert(probe: &FuncBuilder<'_>, node: NodeId) -> bool {
    matches!(
        probe.kind_of(node),
        Some(
            syntax::NUMERIC_LITERAL
                | syntax::STRING_LITERAL
                | syntax::TRUE_KEYWORD
                | syntax::FALSE_KEYWORD
                | syntax::NULL_KEYWORD
                | syntax::ARROW_FUNCTION
                | syntax::FUNCTION_EXPRESSION
        )
    )
}

/// Whether what runs between two steps may change a table it is stepping: any
/// code but the reads of a nested pattern of names.
fn may_change_what_is_stepped(probe: &FuncBuilder<'_>, node: NodeId) -> bool {
    match probe.kind_of(node) {
        Some(
            syntax::IDENTIFIER
            | syntax::DOT_DOT_DOT_TOKEN
            | syntax::EQUALS_TOKEN
            | syntax::OMITTED_EXPRESSION,
        ) => false,
        Some(syntax::ARRAY_BINDING_PATTERN | syntax::BINDING_ELEMENT) => probe
            .children(node)
            .into_iter()
            .any(|part| may_change_what_is_stepped(probe, part)),
        _ => !is_inert(probe, node),
    }
}

impl FuncBuilder<'_> {
    /// Lower `pattern`, which names something, over `value`: erased, or a
    /// synchronous generator.
    ///
    /// The rest element steps to the end, so nothing is closed after it; a
    /// pattern without one closes what its last step did not finish.
    pub(super) fn step_an_arrival(
        &mut self,
        pattern: NodeId,
        value: ValueId,
        into: Into,
    ) -> Result<(), Diagnostic> {
        let arrived = match self.values[value.0 as usize].ty.clone() {
            HirType::Managed(ManagedType::Object(ty)) => Arrived {
                at: pattern,
                value,
                kind: None,
                generators: vec![ty],
            },
            _ => self.what_arrived(pattern, value)?,
        };
        let closes = self.closes_between_steps(pattern, &arrived)?;
        let origin = self.origin(pattern);
        let mut done = None;
        for (position, element) in self.children(pattern).into_iter().enumerate() {
            match self.stepped_element(element)? {
                Element::Hole => {
                    done = Some(self.step_once(&arrived, position, done, &origin)?.1);
                }
                Element::Rest(target) => {
                    let place = self.between_steps(&arrived, closes, |this| {
                        this.place_of_an_element(target, into)
                    })?;
                    let rest = self.rest_of(&arrived, position, done, &origin)?;
                    return self.store_an_element(target, rest, into, place);
                }
                Element::One { target, default } => {
                    let place = self.between_steps(&arrived, closes, |this| {
                        this.place_of_an_element(target, into)
                    })?;
                    let (read, finished) = self.step_once(&arrived, position, done, &origin)?;
                    done = Some(finished);
                    self.between_steps(&arrived, closes, |this| {
                        let read = this.defaulted_element(target, default, read)?;
                        this.store_an_element(target, read, into, place)
                    })?;
                }
            }
        }
        self.close_arrived(&arrived, None)
    }

    fn stepped_element(&self, element: NodeId) -> Result<Element, Diagnostic> {
        let parts = self.children(element);
        match self.kind_of(element) {
            Some(syntax::OMITTED_EXPRESSION) => Ok(Element::Hole),
            Some(syntax::BINDING_ELEMENT) if parts.is_empty() => Ok(Element::Hole),
            Some(syntax::BINDING_ELEMENT)
                if parts
                    .iter()
                    .any(|part| self.kind_of(*part) == Some(syntax::DOT_DOT_DOT_TOKEN)) =>
            {
                self.rest_target(element).map(Element::Rest).ok_or_else(|| {
                    self.unsupported(element, "a rest element with no name or pattern")
                })
            }
            Some(syntax::BINDING_ELEMENT) => match binding_element_parts(self, element) {
                Some((_, target, default)) => Ok(Element::One { target, default }),
                None => Err(self.unsupported(element, "a binding of unexpected shape")),
            },
            Some(syntax::SPREAD_ELEMENT) => match parts.as_slice() {
                [target] => Ok(Element::Rest(*target)),
                _ => Err(self.unsupported(element, "a rest element with no target")),
            },
            _ => Ok(match self.assignment_default(element) {
                Some((target, default)) => Element::One {
                    target,
                    default: Some(default),
                },
                None => Element::One {
                    target: element,
                    default: None,
                },
            }),
        }
    }

    /// Where an assigned element goes, which the language evaluates before the
    /// step that supplies it: `[o().x] = it` calls `o` first. A nested pattern
    /// evaluates its own targets, and a binding's name has nothing to evaluate.
    fn place_of_an_element(
        &mut self,
        target: NodeId,
        into: Into,
    ) -> Result<Option<Place>, Diagnostic> {
        match into {
            Into::Places if !self.is_a_nested_pattern(target) => self.place_of(target).map(Some),
            _ => Ok(None),
        }
    }

    fn is_a_nested_pattern(&self, target: NodeId) -> bool {
        matches!(
            self.kind_of(target),
            Some(
                syntax::ARRAY_BINDING_PATTERN
                    | syntax::OBJECT_BINDING_PATTERN
                    | syntax::ARRAY_LITERAL_EXPRESSION
                    | syntax::OBJECT_LITERAL_EXPRESSION
            )
        )
    }

    /// The erased `read` of an element, or its default where that is
    /// `undefined`. A nested pattern takes either as it is, erased: it asks
    /// what arrived there in turn.
    fn defaulted_element(
        &mut self,
        target: NodeId,
        default: Option<NodeId>,
        read: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let nested = self.is_a_nested_pattern(target);
        let Some(default) = default else {
            return if nested {
                Ok(read)
            } else {
                claimed_reads::element(self, target, read)
            };
        };
        let Some(absent) = self.defaulted_when(target, target, read)? else {
            return Ok(read);
        };
        if nested {
            self.lower_branching_value_at(
                target,
                HirType::Erased,
                absent,
                Branch::Expression(default),
                Branch::Value(read),
            )
        } else {
            self.lower_branching_value(
                target,
                absent,
                Branch::Expression(default),
                Branch::Present(read),
            )
        }
    }

    fn store_an_element(
        &mut self,
        target: NodeId,
        value: ValueId,
        into: Into,
        place: Option<Place>,
    ) -> Result<(), Diagnostic> {
        let nested = self.is_a_nested_pattern(target);
        match (into, place) {
            (Into::Names(scope), _) if nested => self.bind_pattern(target, value, scope),
            (Into::Names(scope), _) => {
                let symbol = self
                    .node(target)
                    .symbol
                    .ok_or_else(|| self.unsupported(target, "an unresolved binding"))?;
                self.bind_pattern_value(target, symbol.0, value, scope)
            }
            (Into::Places, Some(place)) => self.write_place(target, &place, value),
            (Into::Places, None) => self.assign_pattern(target, value),
        }
    }

    /// Whether a throw between two steps has a generator to close, with the
    /// calls such a throw can come from marked to be tested. A generator is the
    /// one source here whose close runs anything.
    fn closes_between_steps(
        &mut self,
        pattern: NodeId,
        arrived: &Arrived,
    ) -> Result<bool, Diagnostic> {
        let between = code_between_steps(self, pattern);
        if between.is_empty() || arrived.generators.is_empty() {
            return Ok(false);
        }
        let mut handled = Vec::new();
        for region in between {
            if let Some((call, why)) = self.call_within(region, &mut handled) {
                return Err(self.unsupported(
                    call,
                    &format!("an array pattern whose throw cannot reach IteratorClose: {why}"),
                ));
            }
        }
        self.raising_calls.extend(handled);
        Ok(true)
    }

    /// Lower what runs between two steps, closing the source where it throws.
    fn between_steps<T>(
        &mut self,
        arrived: &Arrived,
        closes: bool,
        lower: impl FnOnce(&mut Self) -> Result<T, Diagnostic>,
    ) -> Result<T, Diagnostic> {
        if !closes {
            return lower(self);
        }
        let mut lowered = None;
        self.lower_closing_region(arrived.at, Exit::Arrived(arrived.clone()), |this| {
            lowered = Some(lower(this)?);
            Ok(())
        })?;
        lowered.ok_or_else(|| self.unsupported(arrived.at, "an element that was not lowered"))
    }

    /// Which iterable `value` is, asked once, in the order the language's own
    /// built-ins make cheapest to tell apart.
    ///
    /// - **An array or a typed array** is read by position while it is stepped,
    ///   so code between two steps sees what it changed.
    /// - **A string, a `Set` and a `Map`** are walked into an array first. A
    ///   string cannot change. A table can, by code between two steps, and there
    ///   the program stops by name rather than answer from the copy.
    /// - **A generator** is resumed through its slot.
    /// - **An object of the program's own with a `[Symbol.iterator]`** stops by
    ///   name: the implicit-call analysis does not know that this site reaches
    ///   its `next`.
    /// - **Anything else** is not iterable, and `GetIterator` throws.
    fn what_arrived(&mut self, pattern: NodeId, value: ValueId) -> Result<Arrived, Diagnostic> {
        let origin = self.origin(pattern);
        let generators = self.synchronous_generators();
        let known = self.new_block();
        let stepped = self.push_block_param(known, HirType::Erased, origin.clone());
        let kind = self.push_block_param(known, KIND, origin.clone());

        let changes = self
            .children(pattern)
            .into_iter()
            .any(|element| may_change_what_is_stepped(self, element));
        self.a_tuple_arrives(known, pattern, value, changes)?;
        let array = self.native_test(Native::Array, value, &origin);
        self.arrives_as(known, (array, ARRAY), &origin, |_| Ok(value))?;
        let string = self.has_tag(value, tags::STRING, &origin);
        self.arrives_as(known, (string, ARRAY), &origin, |this| {
            this.collected(pattern, value, HirType::Managed(ManagedType::String))
        })?;
        for (at, generator) in (GENERATORS..).zip(&generators) {
            let is = self.push(
                OpKind::InstanceOf {
                    value,
                    classes: vec![*generator],
                    test: ClassTest::Class,
                },
                HirType::Bool,
                origin.clone(),
            );
            self.arrives_as(known, (is, at), &origin, |_| Ok(value))?;
        }
        let view = self.native_test(Native::TypedArray, value, &origin);
        self.arrives_as(known, (view, VIEW), &origin, |_| Ok(value))?;
        let any = || Box::new(HirType::Erased);
        for (native, table) in [
            (Native::Set, ManagedType::Set(any())),
            (Native::Map, ManagedType::Map(any(), any())),
        ] {
            let is = self.native_test(native, value, &origin);
            if changes {
                self.stop_when(
                    pattern,
                    is,
                    "an array pattern over a `Map` or a `Set`, with code between two elements \
                     that could change it",
                );
            } else {
                self.arrives_as(known, (is, ARRAY), &origin, |this| {
                    this.collected(pattern, value, HirType::Managed(table))
                })?;
            }
        }
        let iterables = self.own_iterables();
        if !iterables.is_empty() {
            let is = self.push(
                OpKind::InstanceOf {
                    value,
                    classes: iterables,
                    test: ClassTest::Class,
                },
                HirType::Bool,
                origin.clone(),
            );
            self.stop_when(
                pattern,
                is,
                "an array pattern stepping an object through its own `[Symbol.iterator]`",
            );
        }
        self.throw_provided_error(pattern, "TypeError", "the value is not iterable")?;
        if !self.is_terminated() {
            self.terminate(Terminator::Unreachable);
        }
        self.switch_to(known);
        Ok(Arrived {
            at: pattern,
            value: stepped,
            kind: Some(kind),
            generators,
        })
    }

    /// Ask whether `value` is a tuple the program writes, whose elements are
    /// copied out of its fields into an array. Asked before the array test,
    /// which a tuple passes. Code between two steps could change the tuple, and
    /// there the program stops by name rather than answer from the copy.
    fn a_tuple_arrives(
        &mut self,
        known: BlockId,
        pattern: NodeId,
        value: ValueId,
        changes: bool,
    ) -> Result<(), Diagnostic> {
        let origin = self.origin(pattern);
        let tuples = self.written_tuples.clone();
        for tuple in tuples.get_or_init(|| written_tuples(self)) {
            let is = self.push(
                OpKind::InstanceOf {
                    value,
                    classes: vec![*tuple],
                    test: ClassTest::Class,
                },
                HirType::Bool,
                origin.clone(),
            );
            if changes {
                self.stop_when(
                    pattern,
                    is,
                    "an array pattern over a tuple of unknown type, with code between two \
                     elements that could change it",
                );
            } else {
                self.arrives_as(known, (is, ARRAY), &origin, |this| {
                    this.tuple_elements(pattern, value, *tuple)
                })?;
            }
        }
        Ok(())
    }

    /// The fields of `value`, a `tuple`, as a new array of erased elements.
    fn tuple_elements(
        &mut self,
        pattern: NodeId,
        value: ValueId,
        tuple: TypeId,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(pattern);
        let layout = self.layout_of(pattern, tuple)?;
        let elements = match self.snapshot.types.get(tuple.0 as usize).map(|r| &r.kind) {
            Some(TypeKind::Tuple(shape)) => shape.elements.clone(),
            _ => Vec::new(),
        };
        let any = HirType::Managed(ManagedType::Array(Box::new(HirType::Erased)));
        let array = self.lower_empty_array(pattern, any)?;
        let object = self.push(
            OpKind::unerase(value),
            HirType::Managed(ManagedType::Object(tuple)),
            origin.clone(),
        );
        for (field, slot) in (0..).zip(&layout.fields) {
            let read = self.push(
                OpKind::FieldGet { object, field },
                slot.ty.clone(),
                origin.clone(),
            );
            let absent = elements
                .get(field as usize)
                .map_or(Absent::Undefined, |ty| absent_of_result(self.snapshot, *ty));
            let element = self.erased(read, absent, &origin);
            let append = self.collection_append(pattern, &HirType::Erased, None)?;
            self.append_collection_value(append, array, element, &origin);
        }
        Ok(self.erased(array, Absent::Impossible, &origin))
    }

    /// Where `is` holds, what `lower` answers is what is stepped, as `kind`;
    /// where it does not, carry on asking.
    fn arrives_as(
        &mut self,
        known: BlockId,
        (is, kind): (ValueId, i32),
        origin: &Origin,
        lower: impl FnOnce(&mut Self) -> Result<ValueId, Diagnostic>,
    ) -> Result<(), Diagnostic> {
        let (taken, otherwise) = self.split_on(is);
        self.switch_to(taken);
        self.lower_arm(|this| {
            let stepped = lower(this)?;
            let kind = this.push(OpKind::ConstInt(i128::from(kind)), KIND, origin.clone());
            this.terminate(Terminator::Jump {
                target: known,
                args: vec![stepped, kind],
            });
            Ok(())
        })?;
        self.switch_to(otherwise);
        Ok(())
    }

    /// `value`, which is a `sequence`, walked into an array of its elements.
    fn collected(
        &mut self,
        pattern: NodeId,
        value: ValueId,
        sequence: HirType,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(pattern);
        let any = HirType::Managed(ManagedType::Array(Box::new(HirType::Erased)));
        // A `Map`'s elements are its `[key, value]` pairs.
        let array = if matches!(sequence, HirType::Managed(ManagedType::Map(..))) {
            HirType::Managed(ManagedType::Array(Box::new(any)))
        } else {
            any
        };
        let sequence = self.push(OpKind::unerase(value), sequence, origin.clone());
        let walk = self.collection_walk(pattern, sequence, None)?;
        let elements = self.collect_a_walk(pattern, pattern, sequence, walk, &array)?;
        Ok(self.erased(elements, Absent::Impossible, &origin))
    }

    fn has_tag(&mut self, value: ValueId, tag: u32, origin: &Origin) -> ValueId {
        let unsigned = HirType::Int {
            bits: 32,
            signed: false,
        };
        let held = self.push(OpKind::TagOf { value }, unsigned.clone(), origin.clone());
        let wanted = self.push(OpKind::ConstInt(i128::from(tag)), unsigned, origin.clone());
        self.compare(BinOp::Eq, held, wanted, origin)
    }

    /// One step, the pattern's `position`th: the element, erased, and whether
    /// the source is done, where the element is `undefined`. A source an
    /// earlier step finished is not stepped again.
    fn step_once(
        &mut self,
        arrived: &Arrived,
        position: usize,
        done: Option<ValueId>,
        origin: &Origin,
    ) -> Result<(ValueId, ValueId), Diagnostic> {
        #[allow(clippy::cast_precision_loss)]
        let at = position as f64;
        let stepped = self.new_block();
        let element = self.push_block_param(stepped, HirType::Erased, origin.clone());
        let finished = self.push_block_param(stepped, HirType::Bool, origin.clone());
        if let Some(done) = done {
            let (over, going) = self.split_on(done);
            self.switch_to(over);
            self.no_more(stepped, origin);
            self.switch_to(going);
        }
        let index = self.push(OpKind::ConstFloat(at), HirType::NUMBER, origin.clone());
        self.step_at(arrived, index, stepped, origin)?;
        self.switch_to(stepped);
        Ok((element, finished))
    }

    fn no_more(&mut self, stepped: BlockId, origin: &Origin) {
        let nothing = self.push(OpKind::ConstUndefined, HirType::Erased, origin.clone());
        let done = self.push(OpKind::ConstBool(true), HirType::Bool, origin.clone());
        self.terminate(Terminator::Jump {
            target: stepped,
            args: vec![nothing, done],
        });
    }

    /// Step the source, or read it at `index`, and go to `stepped` with the
    /// element and whether it is done.
    fn step_at(
        &mut self,
        arrived: &Arrived,
        index: ValueId,
        stepped: BlockId,
        origin: &Origin,
    ) -> Result<(), Diagnostic> {
        self.each_generator(arrived, origin, |this, walk, declared| {
            let (step, done) = this.protocol_step(arrived.at, walk, origin)?;
            let (over, going) = this.split_on(done);
            this.switch_to(over);
            this.no_more(stepped, origin);
            this.switch_to(going);
            let element = this.walk_element(walk, step, done, Some(step), origin)?;
            let declared = this.generator_declared(declared).unwrap_or(declared);
            let absent = this
                .snapshot
                .type_arguments
                .get(&declared)
                .and_then(|arguments| arguments.first())
                .map_or(Absent::Undefined, |ty| absent_of_result(this.snapshot, *ty));
            let element = this.erased(element, absent, origin);
            this.terminate(Terminator::Jump {
                target: stepped,
                args: vec![element, done],
            });
            Ok(())
        })?;
        let Some(kind) = arrived.kind else {
            return Ok(());
        };
        let array = self.kind_is(kind, ARRAY, origin);
        let (array, view) = self.split_on(array);
        self.switch_to(array);
        let count = HirType::Int {
            bits: 32,
            signed: false,
        };
        let length = self.runtime_call(
            "nts_array_length",
            vec![arrived.value],
            count,
            origin.clone(),
        );
        let length = self.push(OpKind::Convert(length), HirType::NUMBER, origin.clone());
        let done = self.compare(BinOp::Le, length, index, origin);
        let element = self.element_at(arrived, index, origin);
        self.terminate(Terminator::Jump {
            target: stepped,
            args: vec![element, done],
        });
        // A typed array holds no `undefined`, so one read is the end of it.
        self.switch_to(view);
        let element = self.element_at(arrived, index, origin);
        let done = self.has_tag(element, tags::UNDEFINED, origin);
        self.terminate(Terminator::Jump {
            target: stepped,
            args: vec![element, done],
        });
        Ok(())
    }

    fn element_at(&mut self, arrived: &Arrived, index: ValueId, origin: &Origin) -> ValueId {
        let null_slot = self.null_slot(None, origin);
        self.runtime_call(
            "nts_array_element",
            vec![arrived.value, index, null_slot],
            HirType::Erased,
            origin.clone(),
        )
    }

    fn kind_is(&mut self, held: ValueId, kind: i32, origin: &Origin) -> ValueId {
        let kind = self.push(OpKind::ConstInt(i128::from(kind)), KIND, origin.clone());
        self.compare(BinOp::Eq, held, kind, origin)
    }

    /// Run `lower` in the arm where the source is each generator it can be,
    /// with that generator's walk, and leave the block where it is none: no
    /// block at all where the source's type is the one generator's. `lower`
    /// ends its arm.
    fn each_generator(
        &mut self,
        arrived: &Arrived,
        origin: &Origin,
        mut lower: impl FnMut(&mut Self, &Walk, TypeId) -> Result<(), Diagnostic>,
    ) -> Result<(), Diagnostic> {
        let Some(held) = arrived.kind else {
            for declared in &arrived.generators {
                let walk = self.walk_of(arrived.at, arrived.value, None, 1)?;
                lower(self, &walk, *declared)?;
            }
            return Ok(());
        };
        for (kind, declared) in (GENERATORS..).zip(&arrived.generators) {
            let is = self.kind_is(held, kind, origin);
            let (taken, otherwise) = self.split_on(is);
            self.switch_to(taken);
            self.lower_arm(|this| {
                let frame = this.push(
                    OpKind::unerase(arrived.value),
                    HirType::Managed(ManagedType::Object(*declared)),
                    origin.clone(),
                );
                let walk = this.walk_of(arrived.at, frame, None, 1)?;
                lower(this, &walk, *declared)
            })?;
            self.switch_to(otherwise);
        }
        Ok(())
    }

    /// `...rest`: every element from `position` on, as a new array.
    fn rest_of(
        &mut self,
        arrived: &Arrived,
        position: usize,
        done: Option<ValueId>,
        origin: &Origin,
    ) -> Result<ValueId, Diagnostic> {
        #[allow(clippy::cast_precision_loss)]
        let first = position as f64;
        let any = HirType::Managed(ManagedType::Array(Box::new(HirType::Erased)));
        let rest = self.lower_empty_array(arrived.at, any)?;
        let after = self.new_block();
        if let Some(done) = done {
            let (over, going) = self.split_on(done);
            self.switch_to(over);
            self.jump_to(after);
            self.switch_to(going);
        }
        self.lower_arm(|this| {
            let index = this.synthetic_symbol();
            let start = this.push(OpKind::ConstFloat(first), HirType::NUMBER, origin.clone());
            this.bindings.insert(index, start);
            let record = this.begin_loop(arrived.at, &[index], true, origin)?;
            let stepped = this.new_block();
            let element = this.push_block_param(stepped, HirType::Erased, origin.clone());
            let finished = this.push_block_param(stepped, HirType::Bool, origin.clone());
            let at = this.bindings[&index];
            this.step_at(arrived, at, stepped, origin)?;
            this.switch_to(stepped);
            let more = this.push(
                OpKind::Unary {
                    op: UnOp::Not,
                    operand: finished,
                },
                HirType::Bool,
                origin.clone(),
            );
            this.test_loop(more, &record);
            this.switch_to(record.body);
            let append = this.collection_append(arrived.at, &HirType::Erased, None)?;
            this.append_collection_value(append, rest, element, origin);
            this.end_loop(
                &record,
                Step::Count {
                    name: index,
                    by: 1.0,
                },
            )?;
            this.jump_to(after);
            Ok(())
        })?;
        self.switch_to(after);
        Ok(rest)
    }

    /// `IteratorClose`: a generator is resumed to run its `finally`s, unless it
    /// is done. On a throw's way out, `pending`, what the close raises is
    /// dropped and the throw goes on.
    pub(super) fn close_arrived(
        &mut self,
        arrived: &Arrived,
        pending: Option<ValueId>,
    ) -> Result<(), Diagnostic> {
        if arrived.generators.is_empty() {
            return Ok(());
        }
        let origin = self.origin(arrived.at);
        let closed = self.new_block();
        self.each_generator(arrived, &origin, |this, walk, _| {
            if let Some(close) = Self::generator_close_of(walk, arrived.at) {
                this.close_walked_generator(&close, pending)?;
            }
            if !this.is_terminated() {
                this.jump_to(closed);
            }
            Ok(())
        })?;
        if !self.is_terminated() {
            self.jump_to(closed);
        }
        self.switch_to(closed);
        Ok(())
    }

    /// Whether closing what arrived runs code: a `finally` around a `yield`.
    pub(super) fn closing_arrived_runs_code(&self, arrived: &Arrived) -> bool {
        arrived
            .generators
            .iter()
            .any(|declared| self.closing_a_generator_runs_code(*declared))
    }
}
