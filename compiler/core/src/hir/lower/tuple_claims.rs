//! Tuple types that are a claim about an array.
//!
//! `parts as [number]` calls an array of any length a tuple of one, and the
//! value stays the array it was. JavaScript spreads the array, so a spread that
//! passes the type's positions alone loses the rest of it. A tuple built as one
//! has the length its type says, and its spread stays a read of each position.
//!
//! [`TupleClaims`] is what the whole program asserts: the lengths of the tuples
//! some assertion gives a value not known to have them, with the storage of
//! their elements. A value can only have come from such an assertion where both
//! agree, so a program that makes none keeps the code it had.

use std::mem::{Discriminant, discriminant};

use nts_semantic_schema::{TupleElementKind, TupleType};
use rustc_hash::FxHashSet;

use super::{
    BinOp, Callee, Diagnostic, FuncBuilder, HirType, ManagedType, NodeId, Omitted, OpKind, Origin,
    Terminator, TypeId, TypeKind, ValueId, syntax,
};

/// One claimed length, and how an array of the claimed elements stores them:
/// `None` where the type alone does not say.
type Claim = (usize, Option<Storage>);
type Storage = (Discriminant<HirType>, Option<Discriminant<ManagedType>>);

pub(super) struct TupleClaims(FxHashSet<Claim>);

fn storage(element: &HirType) -> Storage {
    let managed = match element {
        HirType::Managed(managed) => Some(discriminant(managed)),
        _ => None,
    };
    (discriminant(element), managed)
}

impl TupleClaims {
    fn collect(probe: &FuncBuilder<'_>) -> Self {
        let mut assertions = Assertions {
            probe,
            claims: FxHashSet::default(),
            compared: FxHashSet::default(),
            unchecked: FxHashSet::default(),
        };
        for (at, node) in (0..=u32::MAX).zip(&probe.snapshot.nodes) {
            if matches!(
                node.kind,
                nts_semantic_schema::NodeKind::Syntax(
                    syntax::AS_EXPRESSION | syntax::TYPE_ASSERTION_EXPRESSION
                )
            ) {
                assertions.read(NodeId(at));
            }
        }
        Self(assertions.claims)
    }

    fn cover(&self, positions: usize, element: &HirType) -> bool {
        self.0.contains(&(positions, None)) || self.0.contains(&(positions, Some(storage(element))))
    }
}

/// The walk of each assertion's two types together, once per pair.
struct Assertions<'p, 's> {
    probe: &'p FuncBuilder<'s>,
    claims: FxHashSet<Claim>,
    compared: FxHashSet<(TypeId, TypeId)>,
    unchecked: FxHashSet<TypeId>,
}

impl Assertions<'_, '_> {
    fn kind(&self, ty: TypeId) -> Option<&TypeKind> {
        Some(&self.probe.snapshot.types.get(ty.0 as usize)?.kind)
    }

    fn read(&mut self, assertion: NodeId) {
        let probe = self.probe;
        let types = &probe.snapshot.node_types;
        let children = probe.children(assertion);
        let operand = match probe.kind_of(assertion) {
            Some(syntax::AS_EXPRESSION) => children.first(),
            _ => children.last(),
        };
        let Some((&operand, &to)) = operand.zip(types.get(&assertion)) else {
            return;
        };
        let operand = probe.through_parentheses(operand);
        // A literal written with the tuple's own number of elements is one.
        if probe.kind_of(operand) == Some(syntax::ARRAY_LITERAL_EXPRESSION)
            && let Some(TypeKind::Tuple(tuple)) = self.kind(to)
        {
            let written = probe.children(operand);
            if written.len() == tuple.elements.len()
                && written
                    .iter()
                    .all(|&at| probe.kind_of(at) != Some(syntax::SPREAD_ELEMENT))
            {
                for (at, position) in written.into_iter().zip(tuple.elements.clone()) {
                    self.compare(types.get(&at).copied(), position);
                }
                return;
            }
        }
        self.compare(types.get(&operand).copied(), to);
    }

    /// What asserting a value typed `from` to be `to` claims.
    fn compare(&mut self, from: Option<TypeId>, to: TypeId) {
        let Some(from) = from else {
            return self.trust(to);
        };
        if from == to || !self.compared.insert((from, to)) {
            return;
        }
        match self.kind(from) {
            Some(TypeKind::Union(members)) => {
                for member in members.clone() {
                    self.compare(Some(member), to);
                }
                return;
            }
            // Nothing that holds an array.
            Some(
                TypeKind::Never
                | TypeKind::Void
                | TypeKind::Undefined
                | TypeKind::Null
                | TypeKind::Boolean
                | TypeKind::Number
                | TypeKind::BigInt
                | TypeKind::String
                | TypeKind::Symbol
                | TypeKind::UniqueSymbol
                | TypeKind::Literal(_)
                | TypeKind::Function(_),
            ) => return,
            _ => {}
        }
        match self.kind(to) {
            Some(TypeKind::Union(members)) => {
                let members = members.clone();
                if !members.contains(&from) {
                    for member in members {
                        self.compare(Some(from), member);
                    }
                }
            }
            Some(TypeKind::Tuple(tuple)) => {
                let positions = tuple.elements.clone();
                match self.kind(from) {
                    Some(TypeKind::Tuple(given)) if given.elements.len() == positions.len() => {
                        for (given, position) in given.elements.clone().into_iter().zip(positions) {
                            self.compare(Some(given), position);
                        }
                    }
                    Some(TypeKind::Array(element)) => {
                        let element = *element;
                        self.claim(to);
                        for position in positions {
                            self.compare(Some(element), position);
                        }
                    }
                    _ => self.trust(to),
                }
            }
            Some(&TypeKind::Array(element)) => match self.kind(from) {
                Some(&TypeKind::Array(given)) => self.compare(Some(given), element),
                Some(TypeKind::Tuple(given)) => {
                    for given in given.elements.clone() {
                        self.compare(Some(given), element);
                    }
                }
                _ => self.trust(to),
            },
            Some(TypeKind::Object { properties }) => {
                let Some(TypeKind::Object { properties: given }) = self.kind(from) else {
                    return self.trust(to);
                };
                let pairs: Vec<_> = properties
                    .iter()
                    .filter_map(|to| {
                        let from = given.iter().find(|from| from.name == to.name)?;
                        Some((from.ty, to.ty))
                    })
                    .collect();
                for (from, to) in pairs {
                    self.compare(Some(from), to);
                }
            }
            // A `Map`, a `Promise`: what each keeps, in order.
            _ => match (self.arguments(from), self.arguments(to)) {
                (Some(given), Some(wanted)) if given.len() == wanted.len() => {
                    for (from, to) in given.into_iter().zip(wanted) {
                        self.compare(Some(from), to);
                    }
                }
                _ => self.trust(to),
            },
        }
    }

    fn arguments(&self, ty: TypeId) -> Option<Vec<TypeId>> {
        self.probe.snapshot.type_arguments.get(&ty).cloned()
    }

    /// Every tuple inside a type given to a value the program knows nothing of.
    fn trust(&mut self, to: TypeId) {
        if !self.unchecked.insert(to) {
            return;
        }
        let inner = match self.kind(to) {
            Some(TypeKind::Union(members) | TypeKind::Intersection(members)) => members.clone(),
            Some(&TypeKind::Array(element)) => vec![element],
            Some(TypeKind::Tuple(tuple)) => {
                let positions = tuple.elements.clone();
                self.claim(to);
                positions
            }
            Some(TypeKind::Object { properties }) => {
                properties.iter().map(|property| property.ty).collect()
            }
            _ => Vec::new(),
        };
        let arguments = self.arguments(to).unwrap_or_default();
        for ty in inner.into_iter().chain(arguments) {
            self.trust(ty);
        }
    }

    fn claim(&mut self, tuple: TypeId) {
        let Some(TypeKind::Tuple(shape)) = self.kind(tuple) else {
            return;
        };
        if !is_fixed(shape) {
            return;
        }
        let positions = shape.elements.len();
        let element = match self.probe.represent(tuple) {
            Some(HirType::Managed(ManagedType::Array(element))) => Some(storage(&element)),
            // Held as fields, which no array is.
            Some(HirType::Managed(ManagedType::Object(_))) => return,
            _ => None,
        };
        self.claims.insert((positions, element));
    }
}

fn is_fixed(tuple: &TupleType) -> bool {
    tuple.element_flags.iter().all(|flag| {
        matches!(
            flag,
            TupleElementKind::Required | TupleElementKind::Optional
        )
    })
}

/// A spread whose value may have another length than its tuple type.
#[derive(Clone, Copy)]
pub(super) struct ClaimedSpread<'a> {
    pub(super) call: NodeId,
    pub(super) operand: NodeId,
    pub(super) array: ValueId,
    pub(super) positions: &'a [TypeId],
    /// How many arguments are before it.
    pub(super) prefix: usize,
}

/// The arguments a claimed spread supplies, each with the type its position has.
#[derive(Default)]
pub(super) struct ClaimedArguments {
    pub(super) values: Vec<ValueId>,
    pub(super) sources: Vec<(NodeId, Option<TypeId>)>,
}

impl FuncBuilder<'_> {
    /// Whether `value` is an array that some assertion may have called a tuple of
    /// `positions`.
    pub(super) fn is_a_claimed_tuple(&self, value: ValueId, positions: usize) -> bool {
        let HirType::Managed(ManagedType::Array(element)) = &self.values[value.0 as usize].ty
        else {
            return false;
        };
        self.snapshot
            .tuple_claims
            .get_or_init(|| TupleClaims::collect(&FuncBuilder::probe(self.snapshot)))
            .cover(positions, element)
    }

    /// Stop where a claimed tuple has a length its type does not, at a spread
    /// with more arguments after it: their positions follow from the type.
    pub(super) fn stop_unless_as_long(&mut self, spread: &ClaimedSpread<'_>) {
        self.stop_where_length(
            spread.operand,
            spread.array,
            BinOp::Ne,
            spread.positions.len(),
            "a spread of another number of elements than its tuple type says, before another \
             argument",
        );
    }

    pub(super) fn stop_where_longer(
        &mut self,
        at: NodeId,
        array: ValueId,
        positions: usize,
        what: &str,
    ) {
        self.stop_where_length(at, array, BinOp::Gt, positions, what);
    }

    fn stop_where_length(
        &mut self,
        at: NodeId,
        array: ValueId,
        op: BinOp,
        positions: usize,
        what: &str,
    ) {
        let origin = self.origin(at);
        let length = self.push(OpKind::Length(array), HirType::NUMBER, origin.clone());
        let positions = self.position(positions, &origin);
        let stops = OpKind::Binary {
            op,
            lhs: length,
            rhs: positions,
        };
        let stops = self.push(stops, HirType::Bool, origin);
        self.stop_when(at, stops, what);
    }

    fn position(&mut self, at: usize, origin: &Origin) -> ValueId {
        #[allow(clippy::cast_precision_loss)]
        let at = at as f64;
        self.push(OpKind::ConstFloat(at), HirType::NUMBER, origin.clone())
    }

    /// `f(...parts)` as the last argument, `parts` a claimed tuple: every
    /// parameter the array can reach, read by the array's own length.
    ///
    /// A position the type names and the parameter requires is read as any
    /// tuple's. One the parameter can do without is read where the array has it
    /// and is absent where it does not, and so is each parameter past the type's
    /// positions. A rest parameter takes what is left.
    pub(super) fn claimed_arguments(
        &mut self,
        spread: ClaimedSpread<'_>,
        rest: Option<usize>,
        arity: Option<usize>,
    ) -> Result<ClaimedArguments, Diagnostic> {
        let ClaimedSpread {
            call,
            operand,
            array,
            positions,
            prefix,
        } = spread;
        let shapes = self.parameter_shapes(call);
        let mut given = ClaimedArguments::default();
        let slots = arity.unwrap_or(shapes.len()).saturating_sub(prefix);
        for (offset, &position) in positions.iter().enumerate().take(slots) {
            let at = prefix + offset;
            let absent = if self.declared_default(call, at).is_some() {
                Some(true)
            } else {
                shapes
                    .get(at)
                    .filter(|(optional, _)| *optional)
                    .map(|_| false)
            };
            if let Some(defaulted) = absent {
                given
                    .values
                    .push(self.claimed_position(&spread, offset, defaulted)?);
                given.sources.push((operand, None));
            } else {
                let value = self.read_spread_position(array, offset, position, operand)?;
                let value = self.coerce_to_parameter(call, at, value, operand, Some(position))?;
                given.values.push(value);
                given.sources.push((operand, Some(position)));
            }
        }
        for omitted in self.omitted_after(call, prefix + given.values.len()) {
            let offset = given.values.len();
            if offset >= slots || given.values.len() < positions.len() {
                break;
            }
            let defaulted = matches!(omitted, Omitted::Default(..));
            given
                .values
                .push(self.claimed_position(&spread, offset, defaulted)?);
            given.sources.push((operand, None));
        }
        let taken = given.values.len();
        if rest == Some(prefix + taken) {
            let tail = self.claimed_rest(&spread, taken)?;
            given.values.push(tail);
            given.sources.push((operand, None));
        } else if rest.is_none() && arity.is_none() {
            // A rest parameter typed by a tuple, whose body has the tuple's
            // positions for parameters and builds it again from them.
            self.stop_where_longer(
                operand,
                array,
                taken,
                "a spread of more elements than its tuple type says, into a rest parameter typed \
                 by a tuple",
            );
        }
        Ok(given)
    }

    /// The argument at `offset` of a claimed spread, where the parameter can be
    /// absent: held with its tag until the parameter's default has been decided.
    fn claimed_position(
        &mut self,
        spread: &ClaimedSpread<'_>,
        offset: usize,
        defaulted: bool,
    ) -> Result<ValueId, Diagnostic> {
        let &ClaimedSpread {
            call,
            operand,
            array,
            positions,
            prefix,
        } = spread;
        let at = prefix + offset;
        let origin = self.origin(operand);
        let want = self.parameter_representation(call, at);
        let here = defaulted && self.parameter_entry_for_call(call).is_none();
        let ty = want.clone().filter(|_| !here).unwrap_or(HirType::Erased);
        let join = self.new_block();
        let answer = self.push_block_param(join, ty.clone(), origin.clone());
        let found = self.new_block();
        let missing = self.new_block();
        let length = self.push(OpKind::Length(array), HirType::NUMBER, origin.clone());
        let index = self.position(offset, &origin);
        self.branch_before(index, length, found, missing, &origin);

        self.switch_to(found);
        let read = if let Some(&position) = positions.get(offset) {
            let value = self.read_spread_position(array, offset, position, operand)?;
            let value = self.coerce_to_parameter(call, at, value, operand, Some(position))?;
            Some((value, Some(position)))
        } else {
            let HirType::Managed(ManagedType::Array(element)) =
                self.values[array.0 as usize].ty.clone()
            else {
                return Err(self.unsupported(operand, "a spread of something that is not an array"));
            };
            let fits = want
                .as_ref()
                .is_none_or(|want| *want == HirType::Erased || *want == *element);
            if fits {
                let value = self.read_a_position(array, offset, &element, operand)?;
                Some((value, positions.last().copied()))
            } else {
                self.stop_by_name(
                    "a spread of more elements than its tuple type says, to a parameter that \
                     cannot hold them",
                    &origin,
                );
                None
            }
        };
        if let Some((value, position)) = read {
            let value = if ty == HirType::Erased {
                self.erase_uniform_argument(value, operand, Some((operand, position)))?
            } else {
                value
            };
            self.terminate(Terminator::Jump {
                target: join,
                args: vec![value],
            });
        }

        self.switch_to(missing);
        let absent = if ty == HirType::Erased {
            self.push(OpKind::ConstUndefined, HirType::Erased, origin)
        } else {
            self.absent_argument(call, at)?
        };
        self.terminate(Terminator::Jump {
            target: join,
            args: vec![absent],
        });
        self.switch_to(join);
        Ok(answer)
    }

    /// What a rest parameter gets of a claimed spread: its elements from `from`.
    fn claimed_rest(
        &mut self,
        spread: &ClaimedSpread<'_>,
        from: usize,
    ) -> Result<ValueId, Diagnostic> {
        let &ClaimedSpread {
            call,
            operand,
            array,
            prefix,
            ..
        } = spread;
        let at = prefix + from;
        if self.rest_array_type(call, at)? == self.values[array.0 as usize].ty {
            let checked = self.parameter_type_id(call, at);
            return self.array_from_position(operand, array, from, checked, "a spread");
        }
        self.stop_where_longer(
            operand,
            array,
            from,
            "a spread of more elements than its tuple type says, into a rest parameter whose \
             elements are held otherwise",
        );
        self.gather_rest(call, at, &[])
    }

    /// `array.slice(position)`, as a spread or a rest element copies it.
    pub(super) fn array_from_position(
        &mut self,
        at: NodeId,
        array: ValueId,
        position: usize,
        checked: Option<TypeId>,
        what: &str,
    ) -> Result<ValueId, Diagnostic> {
        let ty = self.values[array.0 as usize].ty.clone();
        let HirType::Managed(ManagedType::Array(element)) = &ty else {
            return Err(self.unsupported(at, "a tail of something that is not an array"));
        };
        let origin = self.origin(at);
        let helper = self.slice_helper(at, element, what)?;
        let from = self.position(position, &origin);
        let to = self.push(OpKind::Length(array), HirType::NUMBER, origin.clone());
        let tail = self.push(
            OpKind::Call {
                callee: Callee::External(helper.to_owned()),
                args: vec![array, from, to],
                frame: None,
            },
            ty,
            origin.clone(),
        );
        self.iterated_copy(checked, tail, helper, &origin);
        Ok(tail)
    }
}
