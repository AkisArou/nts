//! An array pattern of elisions over a value whose type says nothing about it.
//!
//! `function f([,]: any)` steps whatever iterator the caller's value has, once
//! per elision, and the language decides what that is at run time: an array, a
//! string, a `Map`, a generator, an object of the program's own with a
//! `[Symbol.iterator]`, or nothing iterable at all. An erased value carries the
//! answer in its tag and its class, so the pattern asks, in that order.

use nts_semantic_schema::{NodeId, TypeId, syntax};

use super::{
    BinOp, BlockId, ClassTest, Diagnostic, FuncBuilder, HirType, ManagedType, Native, OpKind,
    Origin, PatternScope, Terminator, ValueId, abstract_generator_kind,
};
use crate::hir::{GeneratorKind, SYNTHETIC_GENERATOR_FRAMES, tags};

/// Whether `pattern` is an array pattern of elisions and nothing else: `[,]`,
/// `[, ,]`. It binds no name, so stepping is all it does -- and stepping is
/// what tells the iterables apart.
///
/// `[]` is not one: it takes no step at all, and the JVM lane holds it.
pub(super) fn elisions_only(probe: &FuncBuilder<'_>, pattern: NodeId) -> bool {
    if probe.kind_of(pattern) != Some(syntax::ARRAY_BINDING_PATTERN) {
        return false;
    }
    let elements = probe.children(pattern);
    !elements.is_empty()
        && elements.iter().all(|element| {
            probe.kind_of(*element) == Some(syntax::BINDING_ELEMENT)
                && probe.children(*element).is_empty()
        })
}

/// Whether `pattern` is an array pattern that names nothing: `[]`, `[,]`,
/// `[, ,]`, as a binding (`const [,] = v`) or as an assignment target
/// (`[,] = v`, `for ([] of vs)`).
///
/// Such a pattern reads no element, so no element read can stand in for the
/// specification's first step, `GetIterator`, which throws a `TypeError` over
/// a value that is not iterable. [`FuncBuilder::get_iterator_of_a_nameless_pattern`]
/// takes that step for it.
pub(super) fn names_nothing(probe: &FuncBuilder<'_>, pattern: NodeId) -> bool {
    match probe.kind_of(pattern) {
        Some(syntax::ARRAY_BINDING_PATTERN) => probe.children(pattern).iter().all(|element| {
            probe.kind_of(*element) == Some(syntax::BINDING_ELEMENT)
                && probe.children(*element).is_empty()
        }),
        Some(syntax::ARRAY_LITERAL_EXPRESSION) => probe
            .children(pattern)
            .iter()
            .all(|element| probe.kind_of(*element) == Some(syntax::OMITTED_EXPRESSION)),
        _ => false,
    }
}

/// Whether `at` is a pattern [`FuncBuilder::get_iterator_of_a_nameless_pattern`]
/// or [`FuncBuilder::assign_pattern`]'s `RequireObjectCoercible` may guard with a
/// `TypeError` the source never wrote: in JavaScript, an array pattern that names
/// nothing, or an empty object pattern written as an assignment target. Asked by
/// the throwing analysis, before anything is lowered, so a `try` around a call
/// to the function catches it. A superset of where the guard throws: which
/// representation arrives is decided at lowering.
pub(super) fn a_nameless_pattern_can_throw(probe: &FuncBuilder<'_>, at: NodeId) -> bool {
    let kind = probe.kind_of(at);
    let candidate = match kind {
        Some(syntax::ARRAY_BINDING_PATTERN) => names_nothing(probe, at),
        Some(syntax::ARRAY_LITERAL_EXPRESSION) => {
            names_nothing(probe, at) && an_assignment_pattern(probe, at)
        }
        Some(syntax::OBJECT_LITERAL_EXPRESSION) => {
            probe.children(at).is_empty() && an_assignment_pattern(probe, at)
        }
        _ => false,
    };
    candidate && super::in_javascript(probe, at)
}

/// Whether an array or object literal is written where it is assigned to: the
/// left of `=`, the head of a `for…of` or `for…in`, or an element of a pattern
/// that is.
fn an_assignment_pattern(probe: &FuncBuilder<'_>, at: NodeId) -> bool {
    let mut node = at;
    loop {
        let Some(parent) = probe.syntactic_parent(node) else {
            return false;
        };
        match probe.kind_of(parent) {
            Some(syntax::PARENTHESIZED_EXPRESSION) => node = parent,
            Some(
                syntax::ARRAY_LITERAL_EXPRESSION
                | syntax::OBJECT_LITERAL_EXPRESSION
                | syntax::PROPERTY_ASSIGNMENT
                | syntax::SPREAD_ELEMENT,
            ) => {
                // An element of a literal is a pattern's only where the
                // literal is one, and a property's value only, never its key.
                if probe.kind_of(parent) == Some(syntax::PROPERTY_ASSIGNMENT)
                    && probe.children(parent).first() == Some(&node)
                {
                    return false;
                }
                node = parent;
            }
            Some(syntax::BINARY_EXPRESSION) => {
                return probe.written_target(parent) == Some(node)
                    && probe.syntactic_parent(node) == Some(parent)
                    && probe
                        .children(parent)
                        .get(1)
                        .and_then(|operator| probe.kind_of(*operator))
                        == Some(syntax::EQUALS_TOKEN);
            }
            Some(syntax::FOR_OF_STATEMENT | syntax::FOR_IN_STATEMENT) => {
                return probe.children(parent).first() == Some(&node);
            }
            _ => return false,
        }
    }
}

/// Whether a value of this representation can never be iterable: a boolean, a
/// number, a `bigint` or a symbol. `GetIterator` over one always throws.
pub(super) const fn never_iterable(ty: &HirType) -> bool {
    matches!(
        ty,
        HirType::Bool
            | HirType::Int { .. }
            | HirType::Float { .. }
            | HirType::BigInt
            | HirType::Managed(ManagedType::Symbol)
    )
}

/// Whether `pattern` takes [`FuncBuilder::step_what_arrived`]: elisions over a
/// value whose type says nothing. Asked by the throwing analysis, before
/// anything is lowered: the dispatch throws a `TypeError` the source never
/// wrote, and a `try` around a call to the function needs its raising copy to
/// catch it.
pub(super) fn steps_what_arrives(probe: &FuncBuilder<'_>, pattern: NodeId) -> bool {
    elisions_only(probe, pattern)
        && (probe.type_of(pattern) == Some(HirType::Erased)
            || probe
                .syntactic_parent(pattern)
                .is_some_and(|parameter| takes_any_iterable(probe, parameter)))
}

/// Whether `parameter` is an elision pattern nothing annotates:
/// `function f([,])`, unchecked JavaScript's commonest spelling.
///
/// Its checker type is the pattern's own `[any?]` -- the same type id an
/// explicit `[any?]` has, so the type cannot tell the two apart -- and a
/// caller is free to pass any iterable: test262's `ary-ptrn-elision-exhausted`
/// passes a generator to every kind of function and method. Represented as
/// the array that type names, a generator arrived where an array was wanted.
/// So the declaration decides: such a parameter is erased, in the function
/// (`lower_param_binding`) and at every direct call (`parameter_representation`),
/// and [`FuncBuilder::step_what_arrived`] steps what came.
///
/// One that names something is erased too where a call hands it more than an
/// array ([`super::pattern_stepping::stepped_parameters`]).
///
/// Not with a default, whose own path erases the parameter already, and not a
/// rest, which collects rather than steps.
pub(super) fn takes_any_iterable(probe: &FuncBuilder<'_>, parameter: NodeId) -> bool {
    if probe.kind_of(parameter) != Some(syntax::PARAMETER)
        || probe.annotated(parameter)
        || probe.default_of(parameter).is_some()
    {
        return false;
    }
    if probe.stepped_parameters.contains(&parameter) {
        return true;
    }
    let children = probe.children(parameter);
    !children
        .iter()
        .any(|child| probe.kind_of(*child) == Some(syntax::DOT_DOT_DOT_TOKEN))
        && children.iter().any(|child| elisions_only(probe, *child))
}

impl FuncBuilder<'_> {
    /// `GetIterator` for an array pattern that names nothing ([`names_nothing`]),
    /// where the source's representation decides it. Answers whether the pattern
    /// is lowered; where it is not, the caller lowers it as before.
    ///
    /// - **A boolean, a number, a `bigint` or a symbol** is never iterable, so
    ///   the pattern throws the `TypeError`, whatever it is written in:
    ///   `[,] = true`, `for ([] of [1])`, `const [] = 1`. Lowered as a pattern
    ///   that reads nothing, it threw nothing.
    /// - **A generator** under an assignment pattern steps once per elision, as
    ///   a binding's does: `[,] = gen()` runs its body to the first `yield`.
    /// - **A reference** under an assignment pattern, in JavaScript, throws
    ///   where it is `null`, and is otherwise lowered as before.
    /// - **An erased value** under an *assignment* pattern asks what arrived,
    ///   through [`Self::step_what_arrived`], as the binding form's elisions
    ///   already do: `[,] = null` throws, `[,] = []` takes no step, and a
    ///   generator steps once per elision. A binding `[]` over an erased value
    ///   keeps its own path.
    ///
    /// Any other representation is iterable or refuses where it is read.
    pub(super) fn get_iterator_of_a_nameless_pattern(
        &mut self,
        pattern: NodeId,
        value: ValueId,
        scope: PatternScope,
    ) -> Result<bool, Diagnostic> {
        if !names_nothing(self, pattern) {
            return Ok(false);
        }
        let ty = &self.values[value.0 as usize].ty;
        if never_iterable(ty) {
            let carry_on = self.new_block();
            self.throw_provided_error(pattern, "TypeError", "the value is not iterable")?;
            if !self.is_terminated() {
                self.terminate(Terminator::Jump {
                    target: carry_on,
                    args: Vec::new(),
                });
            }
            self.switch_to(carry_on);
            return Ok(true);
        }
        let assigned = self.kind_of(pattern) == Some(syntax::ARRAY_LITERAL_EXPRESSION);
        if *ty == HirType::Erased && assigned {
            self.step_what_arrived(pattern, value, scope)?;
            return Ok(true);
        }
        if assigned && self.is_a_synchronous_generator(&self.values[value.0 as usize].ty) {
            self.bind_array_pattern_by_stepping(pattern, value, scope)?;
            return Ok(true);
        }
        // A reference stands for `null` too, where the checker's inferred type
        // allows it: `[] = null` lowers its `null` at the pattern's own array
        // type. A binding pattern asks the same through
        // `require_object_coercible`.
        if assigned && matches!(ty, HirType::Managed(_)) && super::in_javascript(self, pattern) {
            self.throw_where_absent(pattern, value)?;
        }
        Ok(false)
    }

    pub(super) fn is_a_synchronous_generator(&self, ty: &HirType) -> bool {
        let HirType::Managed(ManagedType::Object(ty)) = ty else {
            return false;
        };
        let declared = self.generator_declared(*ty).unwrap_or(*ty);
        abstract_generator_kind(self.snapshot, declared) == Some(GeneratorKind::Sync)
    }

    /// `[,]` over an erased value: one step per elision of whichever iterator
    /// arrived.
    ///
    /// - **A built-in iterable** -- an array, a string, a `Map`, a `Set`, a
    ///   typed array -- takes no step: its steps have no effect anything can
    ///   observe, which is the argument the stepping path makes for an array.
    /// - **A generator** steps through its resumption slot, unerased to the
    ///   abstract `Generator<T, …>` its frame extends: the walk a parameter
    ///   declared as one already takes. `suspend` adds the frames to the test
    ///   once it has made them.
    /// - **An object of the program's own with a `[Symbol.iterator]`** stops
    ///   by name. Its steps call its own `next`, which the implicit-call
    ///   analysis does not know this site reaches; a refusal instead would
    ///   refuse every such pattern in a program that merely declares one.
    /// - **Anything else** is not iterable, and the pattern throws the
    ///   `TypeError` `GetIterator` does -- `null` and `undefined` included,
    ///   where [`Self::require_object_coercible`] has not already thrown it.
    ///
    /// Every arm but the first can throw, which is why
    /// [`steps_what_arrives`] puts the function in the throwing set.
    pub(super) fn step_what_arrived(
        &mut self,
        pattern: NodeId,
        value: ValueId,
        scope: PatternScope,
    ) -> Result<(), Diagnostic> {
        let origin = self.origin(pattern);
        let done = self.new_block();
        let builtin = self.a_builtin_iterable(value, &origin);
        self.branch_to(builtin, done);
        for generator in self.synchronous_generators() {
            let is = self.push(
                OpKind::InstanceOf {
                    value,
                    classes: vec![generator],
                    test: ClassTest::Class,
                },
                HirType::Bool,
                origin.clone(),
            );
            let stepping = self.new_block();
            let next = self.new_block();
            self.terminate(Terminator::Branch {
                cond: is,
                then_target: stepping,
                then_args: Vec::new(),
                else_target: next,
                else_args: Vec::new(),
            });
            self.switch_to(stepping);
            let frame = self.push(
                OpKind::unerase(value),
                HirType::Managed(ManagedType::Object(generator)),
                origin.clone(),
            );
            self.bind_array_pattern_by_stepping(pattern, frame, scope)?;
            if !self.is_terminated() {
                self.terminate(Terminator::Jump {
                    target: done,
                    args: Vec::new(),
                });
            }
            self.switch_to(next);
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
            self.terminate(Terminator::Jump {
                target: done,
                args: Vec::new(),
            });
        }
        self.switch_to(done);
        Ok(())
    }

    /// Jump to `target` where `condition` holds, and carry on in a new block
    /// where it does not.
    fn branch_to(&mut self, condition: ValueId, target: BlockId) {
        let carry_on = self.new_block();
        self.terminate(Terminator::Branch {
            cond: condition,
            then_target: target,
            then_args: Vec::new(),
            else_target: carry_on,
            else_args: Vec::new(),
        });
        self.switch_to(carry_on);
    }

    /// Whether an erased value is one of the built-in iterables, through the
    /// tests `instanceof` already makes and a string's tag.
    fn a_builtin_iterable(&mut self, value: ValueId, origin: &Origin) -> ValueId {
        let unsigned = HirType::Int {
            bits: 32,
            signed: false,
        };
        let tag = self.push(OpKind::TagOf { value }, unsigned.clone(), origin.clone());
        let string = self.push(
            OpKind::ConstInt(i128::from(tags::STRING)),
            unsigned,
            origin.clone(),
        );
        let mut any = self.push(
            OpKind::Binary {
                op: BinOp::Eq,
                lhs: tag,
                rhs: string,
            },
            HirType::Bool,
            origin.clone(),
        );
        for native in [Native::Array, Native::Map, Native::Set, Native::TypedArray] {
            let is = self.native_test(native, value, origin);
            any = self.bool_join(any, is, true, origin);
        }
        any
    }

    /// Each synchronous `Generator<T, …>` a frame of this program extends, in
    /// type order so one program emits one chain.
    pub(super) fn synchronous_generators(&self) -> Vec<TypeId> {
        let mut generators: Vec<TypeId> = self
            .generators
            .values()
            .filter_map(|index| {
                let frame = TypeId(SYNTHETIC_GENERATOR_FRAMES + u32::try_from(*index).ok()?);
                self.generator_declared(frame)
            })
            .filter(|declared| {
                abstract_generator_kind(self.snapshot, *declared) == Some(GeneratorKind::Sync)
            })
            .collect();
        generators.sort_unstable_by_key(|ty| ty.0);
        generators.dedup();
        generators
    }

    /// The program's own classes and object literals declaring a
    /// `[Symbol.iterator]`.
    pub(super) fn own_iterables(&self) -> Vec<TypeId> {
        let mut owners: Vec<TypeId> = self
            .hierarchy
            .name
            .keys()
            .copied()
            .filter(|ty| !self.hierarchy.faces.contains(ty))
            .chain(self.hierarchy.literal_methods.owners())
            .filter(|ty| {
                self.well_known_property_key(*ty, nts_semantic_schema::WellKnownSymbol::Iterator)
                    .is_some()
            })
            .collect();
        owners.sort_unstable_by_key(|ty| ty.0);
        owners.dedup();
        owners
    }
}
