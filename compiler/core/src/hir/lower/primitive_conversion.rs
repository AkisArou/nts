//! Lower JavaScript primitive and numeric conversions.

use super::{
    BinOp, BlockId, Diagnostic, FuncBuilder, HirType, LiteralValue, ManagedType, MemberKey, NodeId,
    NumericBuiltin, OpKind, Origin, SemanticSnapshot, Terminator, TypeId, TypeKind, ValueId,
    iterator_calls, syntax,
};

/// The preferred type of a `ToPrimitive` result. Values passed to the runtime
/// use these same discriminants.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PrimitiveHint {
    Default = 0,
    Number = 1,
    String = 2,
}

impl PrimitiveHint {
    fn methods(self) -> [&'static str; 2] {
        match self {
            Self::String => ["toString", "valueOf"],
            Self::Default | Self::Number => ["valueOf", "toString"],
        }
    }
}

fn method_hint(member: &str) -> PrimitiveHint {
    if member == "valueOf" {
        PrimitiveHint::Number
    } else {
        PrimitiveHint::String
    }
}

/// Source operands that can invoke either ordinary conversion method. These
/// edges exist before lowering, so throws from the methods reach the handler
/// surrounding the language operation, including through a compiled caller.
pub(super) fn conversion_inputs(probe: &FuncBuilder<'_>, at: NodeId) -> Vec<NodeId> {
    match probe.kind_of(at) {
        Some(syntax::BINARY_EXPRESSION) => {
            let children = probe.children(at);
            let [left, operator, right] = children.as_slice() else {
                return Vec::new();
            };
            if super::operators::bitwise_operator(probe.kind_of(*operator).unwrap_or_default())
                .is_some()
                || super::assignments::compound_operator(
                    probe.kind_of(*operator).unwrap_or_default(),
                )
                .is_some()
                || matches!(
                    probe.kind_of(*operator),
                    Some(
                        syntax::PLUS_TOKEN
                            | syntax::MINUS_TOKEN
                            | syntax::ASTERISK_TOKEN
                            | syntax::SLASH_TOKEN
                            | syntax::PERCENT_TOKEN
                            | syntax::ASTERISK_ASTERISK_TOKEN
                            | syntax::LESS_THAN_TOKEN
                            | syntax::LESS_THAN_EQUALS_TOKEN
                            | syntax::GREATER_THAN_TOKEN
                            | syntax::GREATER_THAN_EQUALS_TOKEN
                            | syntax::EQUALS_EQUALS_TOKEN
                            | syntax::EXCLAMATION_EQUALS_TOKEN
                    )
                )
            {
                return vec![*left, *right];
            }
            if probe.kind_of(*operator) == Some(syntax::IN_KEYWORD) {
                return vec![*left];
            }
        }
        Some(kind @ (syntax::PREFIX_UNARY_EXPRESSION | syntax::POSTFIX_UNARY_EXPRESSION)) => {
            use nts_semantic_schema::NodeData;
            if kind == syntax::POSTFIX_UNARY_EXPRESSION
                || matches!(probe.node(at).data, NodeData::Children { small, .. }
                    if matches!(small & syntax::prefix_operator::MASK,
                        syntax::prefix_operator::PLUS | syntax::prefix_operator::MINUS |
                        syntax::prefix_operator::TILDE | syntax::prefix_operator::PLUS_PLUS |
                        syntax::prefix_operator::MINUS_MINUS))
            {
                return probe.children(at);
            }
        }
        Some(syntax::ELEMENT_ACCESS_EXPRESSION) => {
            return probe
                .member_reference(at)
                .map(|reference| reference.key)
                .into_iter()
                .collect();
        }
        Some(syntax::COMPUTED_PROPERTY_NAME | syntax::TEMPLATE_SPAN) => {
            return probe.children(at).first().copied().into_iter().collect();
        }
        _ if let Some(site) = probe.invocation(at) => {
            return conversion_call_inputs(probe, at, site.callee);
        }
        _ => {}
    }
    Vec::new()
}

pub(super) fn conversion_can_raise(probe: &FuncBuilder<'_>, at: NodeId) -> bool {
    conversion_inputs(probe, at)
        .into_iter()
        .any(|operand| match probe.type_of(operand) {
            Some(HirType::Erased) => !probe.only_primitives(operand),
            Some(HirType::Managed(ManagedType::Object(ty))) => {
                super::primitive_wrapper::Wrapper::of(ty).is_none()
            }
            Some(HirType::Managed(ManagedType::Symbol)) => !conversion_accepts_symbol(probe, at),
            _ => false,
        })
}

/// The Symbol is already a property key and abstract equality can compare it
/// directly. Explicit String calls also accept it as their original argument.
fn conversion_accepts_symbol(probe: &FuncBuilder<'_>, at: NodeId) -> bool {
    match probe.kind_of(at) {
        Some(syntax::ELEMENT_ACCESS_EXPRESSION | syntax::COMPUTED_PROPERTY_NAME) => true,
        Some(syntax::BINARY_EXPRESSION) => probe.children(at).get(1).is_some_and(|&operator| {
            matches!(
                probe.kind_of(operator),
                Some(
                    syntax::IN_KEYWORD
                        | syntax::EQUALS_EQUALS_TOKEN
                        | syntax::EXCLAMATION_EQUALS_TOKEN
                )
            )
        }),
        Some(syntax::CALL_EXPRESSION) if probe.key_call(at).is_some() => true,
        Some(syntax::CALL_EXPRESSION) => probe.invocation(at).is_some_and(|site| {
            probe
                .builtin_global_reference(site.callee)
                .is_some_and(|global| global.name == "String")
                || probe
                    .member_access(site.callee)
                    .is_some_and(|(_, member)| member == "hasOwnProperty")
        }),
        _ => false,
    }
}

fn conversion_call_inputs(probe: &FuncBuilder<'_>, at: NodeId, callee: NodeId) -> Vec<NodeId> {
    if let Some(call) = probe.key_call(at) {
        return vec![call.key];
    }
    if let Some(global) = probe.builtin_global_reference(callee)
        && matches!(
            global.name.as_str(),
            "Number"
                | "String"
                | "BigInt"
                | "Date"
                | "isNaN"
                | "isFinite"
                | "parseInt"
                | "parseFloat"
                | "encodeURI"
                | "encodeURIComponent"
                | "decodeURI"
                | "decodeURIComponent"
                | "ArrayBuffer"
                | "DataView"
                | "TextEncoder"
                | "TextDecoder"
                | "atob"
                | "btoa"
                | "RegExp"
                | "Symbol"
        )
    {
        return probe.arguments_of(at);
    }
    if let Some((global, member)) = probe.builtin_global_member(callee) {
        match (global.name.as_str(), member.as_str()) {
            ("console", "log") => {
                return super::host_builtins::string_conversion_operands(probe, at);
            }
            ("Math" | "Date" | "String" | "BigInt", _)
            | ("JSON", "parse")
            | ("Number", "parseInt" | "parseFloat") => {
                return probe.arguments_of(at);
            }
            ("Symbol", "for") => return probe.arguments_of(at),
            _ => {}
        }
    }
    if let Some((receiver, member)) = probe.member_access(callee) {
        match probe.type_of(receiver) {
            Some(HirType::Float { .. } | HirType::Int { .. })
                if matches!(
                    member.as_str(),
                    "toString" | "toFixed" | "toPrecision" | "toExponential"
                ) =>
            {
                return probe.arguments_of(at).into_iter().take(1).collect();
            }
            Some(HirType::Managed(ManagedType::Array(_)))
                if matches!(member.as_str(), "join" | "toString") =>
            {
                return std::iter::once(receiver)
                    .chain(probe.arguments_of(at))
                    .collect();
            }
            Some(HirType::Managed(
                ManagedType::String
                | ManagedType::Array(_)
                | ManagedType::Date
                | ManagedType::DataView
                | ManagedType::RegExp,
            )) => return probe.arguments_of(at),
            _ if member == "hasOwnProperty" => return probe.arguments_of(at),
            _ => {}
        }
    }
    super::printed::conversion_inputs(probe, at)
}

const I32: HirType = HirType::Int {
    bits: 32,
    signed: true,
};

/// Which `ToNumber` an erased operand is converted for: the operator's, and
/// so what a value `nts_value_to_number` cannot answer becomes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum NumberHint {
    /// Unary `+` and every implicit `ToNumber`: a bigint is a `TypeError`.
    Number,
    /// `ToNumeric` keeps a bigint.
    Numeric,
    /// `Number(x)`, which converts a bigint.
    Explicit,
}

impl FuncBuilder<'_> {
    /// `BigInt.asIntN(bits, v)` and its unsigned twin.
    pub(super) fn decide_as_n(
        &mut self,
        id: NodeId,
        helper: &str,
        width: NodeId,
        value_node: NodeId,
    ) -> Result<ValueId, Diagnostic> {
        let width_node = width;
        let width = self.lower_expression(width)?;
        let value = self.lower_expecting(value_node, &HirType::Erased)?;
        // Both arguments are evaluated before ToIndex can throw. Keep its
        // comparisons in lowering so the caller can catch the RangeError.
        let width =
            self.builtin_number_argument((id, width_node), NumericBuiltin::BigIntWidth, 1, width)?;
        let width = self.coerce(width, &HirType::NUMBER, id)?;
        self.guard_buffer_length(
            id,
            width,
            "Invalid value: not (convertible to) a safe integer",
        )?;
        let value = self.convert_to_primitive(id, value_node, value, PrimitiveHint::Number)?;
        let value = self.bigint_narrowing_argument(id, value)?;
        let origin = self.origin(id);
        Ok(self.call_runtime(helper, vec![width, value], HirType::BigInt, &origin))
    }

    fn bigint_narrowing_argument(
        &mut self,
        site: NodeId,
        value: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(site);
        let reason = "a BigInt narrowing argument outside the supported bigint and boolean types";
        match self.values[value.0 as usize].ty {
            HirType::BigInt => Ok(value),
            HirType::Bool => Ok(self.push(OpKind::Convert(value), HirType::BigInt, origin)),
            HirType::Erased => {
                let tag = self.primitive_tag(site, value);
                let boolean = self.compare_tag(tag, BinOp::Eq, crate::hir::tags::BOOLEAN, &origin);
                let boolean_entry = self.new_block();
                let bigint_entry = self.new_block();
                let done = self.new_block();
                let answer = self.push_block_param(done, HirType::BigInt, origin.clone());
                self.branch_empty(boolean, boolean_entry, bigint_entry);
                self.switch_to(boolean_entry);
                let boolean = self.push(OpKind::unerase(value), HirType::Bool, origin.clone());
                let converted =
                    self.push(OpKind::Convert(boolean), HirType::BigInt, origin.clone());
                self.terminate(Terminator::Jump {
                    target: done,
                    args: vec![converted],
                });
                self.switch_to(bigint_entry);
                let unsupported =
                    self.compare_tag(tag, BinOp::Ne, crate::hir::tags::BIGINT, &origin);
                self.stop_when(site, unsupported, reason);
                let bigint = self.push(OpKind::unerase(value), HirType::BigInt, origin);
                self.terminate(Terminator::Jump {
                    target: done,
                    args: vec![bigint],
                });
                self.switch_to(done);
                Ok(answer)
            }
            _ => Err(self.unsupported(site, reason)),
        }
    }

    /// Whether the checker's type for this node admits only primitives that
    /// carry their own value -- no object, no array, nothing with a prototype.
    ///
    /// A union of string and boolean qualifies. An object or a primitive that
    /// can throw under `ToNumber` needs the ordinary conversion and tag checks.
    pub(super) fn only_primitives(&self, at: NodeId) -> bool {
        self.numeric_primitives(at, false)
    }

    fn numeric_primitives(&self, at: NodeId, allow_bigint: bool) -> bool {
        let Some(&ty) = self.snapshot.node_types.get(&at) else {
            return false;
        };
        let primitive = |snapshot: &SemanticSnapshot, id: TypeId| {
            match snapshot.types.get(id.0 as usize).map(|record| &record.kind) {
                Some(TypeKind::BigInt | TypeKind::Literal(LiteralValue::BigInt(_))) => allow_bigint,
                Some(
                    TypeKind::Number
                        | TypeKind::String
                        | TypeKind::Boolean
                        | TypeKind::Null
                        | TypeKind::Undefined
                        // A literal is its base type narrowed to one value, and
                        // `"7"` is as much a string as `string` is.
                        | TypeKind::Literal(_)
                ) => true,
                _ => false,
            }
        };
        match self
            .snapshot
            .types
            .get(ty.0 as usize)
            .map(|record| &record.kind)
        {
            Some(TypeKind::Union(members)) => members
                .iter()
                .all(|member| primitive(self.snapshot, *member)),
            _ => primitive(self.snapshot, ty),
        }
    }

    fn erased_primitive_number(
        &mut self,
        id: NodeId,
        value: ValueId,
        hint: NumberHint,
    ) -> Result<ValueId, Diagnostic> {
        self.throw_numeric_tag(id, value, crate::hir::tags::SYMBOL, "Symbol")?;
        if hint == NumberHint::Number {
            self.throw_numeric_tag(id, value, crate::hir::tags::BIGINT, "BigInt")?;
        }
        let helper = if hint == NumberHint::Explicit {
            "nts_value_to_number_explicit"
        } else {
            "nts_value_to_number"
        };
        Ok(self.call_runtime(helper, vec![value], HirType::NUMBER, &self.origin(id)))
    }

    pub(super) fn throw_numeric_tag(
        &mut self,
        at: NodeId,
        value: ValueId,
        wanted: u32,
        name: &str,
    ) -> Result<(), Diagnostic> {
        let origin = self.origin(at);
        let tag = self.push(OpKind::TagOf { value }, I32, origin.clone());
        let matches = self.compare_tag(tag, BinOp::Eq, wanted, &origin);
        let throws = self.new_block();
        let done = self.new_block();
        self.terminate(Terminator::Branch {
            cond: matches,
            then_target: throws,
            then_args: Vec::new(),
            else_target: done,
            else_args: Vec::new(),
        });
        self.switch_to(throws);
        self.throw_provided_error(
            at,
            "TypeError",
            &format!("Cannot convert a {name} value to a number"),
        )?;
        if !self.is_terminated() {
            self.terminate(Terminator::Unreachable);
        }
        self.switch_to(done);
        Ok(())
    }

    pub(super) fn primitive_tag(&mut self, at: NodeId, value: ValueId) -> ValueId {
        self.push(OpKind::TagOf { value }, I32, self.origin(at))
    }

    /// `tag op wanted`, a tag against one of [`super::tags`](crate::hir::tags)'s.
    pub(super) fn compare_tag(
        &mut self,
        tag: ValueId,
        op: BinOp,
        wanted: u32,
        origin: &Origin,
    ) -> ValueId {
        let wanted = self.push(
            OpKind::ConstInt(i128::from(wanted)),
            self.values[tag.0 as usize].ty.clone(),
            origin.clone(),
        );
        self.push(
            OpKind::Binary {
                op,
                lhs: tag,
                rhs: wanted,
            },
            HirType::Bool,
            origin.clone(),
        )
    }

    /// Branch to `object` where `tag` is an object's -- `OBJECT`, `FUNCTION`
    /// or the handle block -- and to `other` for the rest. `NULL` sits between
    /// `OBJECT` and the block and is a primitive here, whose number is 0.
    pub(super) fn branch_on_an_object_tag(
        &mut self,
        tag: ValueId,
        object: BlockId,
        other: BlockId,
        origin: &Origin,
    ) {
        for wanted in [crate::hir::tags::OBJECT, crate::hir::tags::FUNCTION] {
            let is = self.compare_tag(tag, BinOp::Eq, wanted, origin);
            let next = self.new_block();
            self.terminate(Terminator::Branch {
                cond: is,
                then_target: object,
                then_args: Vec::new(),
                else_target: next,
                else_args: Vec::new(),
            });
            self.switch_to(next);
        }
        let from_block = self.compare_tag(tag, BinOp::Ge, crate::hir::tags::HANDLE_BLOCK, origin);
        let below_block = self.new_block();
        self.terminate(Terminator::Branch {
            cond: from_block,
            then_target: below_block,
            then_args: Vec::new(),
            else_target: other,
            else_args: Vec::new(),
        });
        self.switch_to(below_block);
        let in_block = self.compare_tag(
            tag,
            BinOp::Lt,
            crate::hir::tags::HANDLE_BLOCK + crate::hir::tags::HANDLE_BLOCK_SIZE,
            origin,
        );
        self.terminate(Terminator::Branch {
            cond: in_block,
            then_target: object,
            then_args: Vec::new(),
            else_target: other,
            else_args: Vec::new(),
        });
    }

    /// Unary plus and the implicit numeric contracts use `ToNumber`.
    pub(super) fn coerce_to_number(
        &mut self,
        site: NodeId,
        argument: NodeId,
        value: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        self.number_conversion(site, argument, value, NumberHint::Number)
    }

    /// The Number constructor alone accepts bigint and converts it to double.
    pub(super) fn coerce_explicit_number(
        &mut self,
        site: NodeId,
        argument: NodeId,
        value: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        self.number_conversion(site, argument, value, NumberHint::Explicit)
    }

    fn number_conversion(
        &mut self,
        site: NodeId,
        argument: NodeId,
        value: ValueId,
        hint: NumberHint,
    ) -> Result<ValueId, Diagnostic> {
        self.record_cut_native_primitive(site, argument, value);
        let plain = self.numeric_primitives(argument, hint == NumberHint::Explicit);
        let primitive = self.convert_to_primitive(site, argument, value, PrimitiveHint::Number)?;
        self.number_from_primitive(site, primitive, hint, plain && primitive == value)
    }

    pub(super) fn number_from_primitive(
        &mut self,
        site: NodeId,
        value: ValueId,
        hint: NumberHint,
        plain: bool,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(site);
        match self.values[value.0 as usize].kind {
            OpKind::ConstUndefined => {
                return Ok(self.push(OpKind::ConstFloat(f64::NAN), HirType::NUMBER, origin));
            }
            OpKind::ConstNull => {
                return Ok(self.push(OpKind::ConstFloat(0.0), HirType::NUMBER, origin));
            }
            _ => {}
        }
        match self.values[value.0 as usize].ty {
            HirType::Float { .. } | HirType::Int { .. } => Ok(value),
            HirType::Bool => Ok(self.push(OpKind::Convert(value), HirType::NUMBER, origin)),
            HirType::BigInt if hint == NumberHint::Explicit => {
                Ok(self.push(OpKind::Convert(value), HirType::NUMBER, origin))
            }
            HirType::BigInt if hint == NumberHint::Numeric => Ok(value),
            HirType::BigInt => self.numeric_type_error(site, "BigInt"),
            HirType::Managed(ManagedType::Symbol) => self.numeric_type_error(site, "Symbol"),
            HirType::Managed(ManagedType::String) => {
                Ok(self.call_runtime("nts_str_to_number", vec![value], HirType::NUMBER, &origin))
            }
            HirType::Erased if plain => {
                let helper = if hint == NumberHint::Explicit {
                    "nts_value_to_number_explicit"
                } else {
                    "nts_value_to_number"
                };
                Ok(self.call_runtime(helper, vec![value], HirType::NUMBER, &origin))
            }
            HirType::Erased => self.erased_primitive_number(site, value, hint),
            _ => Err(self.unsupported(site, "a conversion to number from this type")),
        }
    }

    /// A 64-bit integer C hands the program as a `number` (`AsNumber<C>`), a
    /// call's result or a callback's argument: exactly, and a `RangeError`
    /// past 2^53, where no number holds every integer. `source` says where it
    /// came from, for the error's message.
    pub(super) fn exact_as_number(
        &mut self,
        id: NodeId,
        value: ValueId,
        source: &str,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(id);
        let integer = self.values[value.0 as usize].ty.clone();
        let HirType::Int { signed, .. } = integer else {
            return Ok(value);
        };
        let (throws, fits) = (self.new_block(), self.new_block());
        let greatest = self.push(OpKind::ConstInt(1 << 53), integer.clone(), origin.clone());
        let above = self.push(
            OpKind::Binary {
                op: BinOp::Gt,
                lhs: value,
                rhs: greatest,
            },
            HirType::Bool,
            origin.clone(),
        );
        let below_or_fits = if signed { self.new_block() } else { fits };
        self.terminate(Terminator::Branch {
            cond: above,
            then_target: throws,
            then_args: Vec::new(),
            else_target: below_or_fits,
            else_args: Vec::new(),
        });
        if signed {
            self.switch_to(below_or_fits);
            let least = self.push(OpKind::ConstInt(-(1 << 53)), integer, origin.clone());
            let below = self.push(
                OpKind::Binary {
                    op: BinOp::Lt,
                    lhs: value,
                    rhs: least,
                },
                HirType::Bool,
                origin.clone(),
            );
            self.terminate(Terminator::Branch {
                cond: below,
                then_target: throws,
                then_args: Vec::new(),
                else_target: fits,
                else_args: Vec::new(),
            });
        }
        self.switch_to(throws);
        let message = format!("{source} an integer past 2^53, which a number cannot hold exactly");
        self.throw_provided_error(id, "RangeError", &message)?;
        if !self.is_terminated() {
            self.terminate(Terminator::Unreachable);
        }
        self.switch_to(fits);
        Ok(self.push(OpKind::Convert(value), HirType::NUMBER, origin))
    }

    /// Keep a typed call in its native representation. An erased or nullable
    /// receiver uses the descriptor, which also handles the primitive arms.
    pub(super) fn convert_to_primitive(
        &mut self,
        site: NodeId,
        operand: NodeId,
        value: ValueId,
        hint: PrimitiveHint,
    ) -> Result<ValueId, Diagnostic> {
        let value = self.claim_as_erased(operand, value);
        let value = match self.values[value.0 as usize].kind {
            OpKind::Erase {
                value: inner,
                absent: super::Absent::Impossible,
                ..
            } if !crate::hir::claims::is_claim(&self.values[inner.0 as usize].kind)
                && matches!(
                    self.values[inner.0 as usize].ty,
                    HirType::Managed(ManagedType::Object(_))
                ) =>
            {
                inner
            }
            _ => value,
        };
        match self.values[value.0 as usize].ty.clone() {
            HirType::Managed(ManagedType::Object(ty)) => {
                self.require_ordinary_primitive_conversion(operand, ty)?;
                if self
                    .absences_of(operand)
                    .is_some_and(|absent| !absent.is_empty())
                {
                    return self.descriptor_to_primitive(site, operand, value, hint);
                }
                if let Some(wrapper) = super::primitive_wrapper::Wrapper::of(ty) {
                    return self.wrapper_primitive(site, value, wrapper, hint);
                }
                if self.has_stored_primitive_method(site, ty) {
                    return self.descriptor_to_primitive(site, operand, value, hint);
                }
                self.typed_to_primitive(site, operand, (value, ty), &hint.methods())
            }
            HirType::Managed(ManagedType::String | ManagedType::Symbol) => {
                let source = self.through_assertions(operand);
                let absent = match self.absences_of(source).as_deref() {
                    Some([crate::hir::tags::NULL]) => super::Absent::Null,
                    Some([crate::hir::tags::UNDEFINED]) => super::Absent::Undefined,
                    _ => {
                        self.record_cut_conversion(site, operand, value);
                        return Ok(value);
                    }
                };
                Ok(self.erased(value, absent, &self.origin(operand)))
            }
            HirType::Erased
                if !self.is_primitive_answer(value)
                    && !self.proven_primitive_operand(operand, value) =>
            {
                self.descriptor_to_primitive(site, operand, value, hint)
            }
            HirType::Managed(ManagedType::Date)
                if hint == PrimitiveHint::Number
                    && self
                        .absences_of(self.through_assertions(operand))
                        .is_some_and(|absent| absent.is_empty()) =>
            {
                Ok(self.call_runtime(
                    "nts_date_value",
                    vec![value],
                    HirType::NUMBER,
                    &self.origin(operand),
                ))
            }
            HirType::Managed(_) => self.descriptor_to_primitive(site, operand, value, hint),
            _ => {
                self.record_cut_conversion(site, operand, value);
                Ok(value)
            }
        }
    }

    pub(super) fn proven_primitive_operand(&self, operand: NodeId, value: ValueId) -> bool {
        if let OpKind::Erase { value: inner, .. } = self.values[value.0 as usize].kind {
            return !crate::hir::claims::is_claim(&self.values[inner.0 as usize].kind)
                && matches!(
                    self.values[inner.0 as usize].ty,
                    HirType::Float { .. }
                        | HirType::Int { .. }
                        | HirType::Bool
                        | HirType::BigInt
                        | HirType::Managed(ManagedType::String | ManagedType::Symbol)
                );
        }
        // The checker's type of a joined binding leaves its other kinds out.
        if self.javascript_binding_read(operand).is_some() {
            return false;
        }
        self.snapshot
            .node_types
            .get(&operand)
            .and_then(|ty| self.answers_a_primitive(*ty))
            == Some(true)
    }

    fn has_stored_primitive_method(&mut self, site: NodeId, ty: TypeId) -> bool {
        self.layout_of(site, ty).is_ok_and(|layout| {
            layout
                .fields
                .iter()
                .any(|field| field.name.is_name("valueOf") || field.name.is_name("toString"))
        })
    }

    fn typed_to_primitive(
        &mut self,
        site: NodeId,
        operand: NodeId,
        (value, ty): (ValueId, TypeId),
        methods: &[&str],
    ) -> Result<ValueId, Diagnostic> {
        for (index, &member) in methods.iter().enumerate() {
            let key = MemberKey::named(member);
            let method = iterator_calls::Method::resolve(self, ty, &key);
            let getter = MemberKey::get(key.key.clone());
            let plan = if member == "valueOf" {
                &self.value_of
            } else {
                &self.printers
            };
            if self.hierarchy.declaring(ty, &getter).is_some()
                || plan.has_setter_only_descendant(self.hierarchy, ty)
            {
                let hint = method_hint(member);
                return self.call_primitive_descriptor(
                    site,
                    operand,
                    value,
                    hint,
                    methods.len() - index == 1,
                );
            }
            let Some(method) = method.filter(|method| !method.targets.is_empty()) else {
                let (plan, hint) = if member == "valueOf" {
                    (&self.value_of, PrimitiveHint::Number)
                } else {
                    (&self.printers, PrimitiveHint::String)
                };
                if plan.a_holder_declares(self.hierarchy, ty) {
                    let only = methods.len() - index == 1;
                    return self.call_primitive_descriptor(site, operand, value, hint, only);
                }
                if member == "toString" {
                    let erased = self.coerce(value, &HirType::Erased, operand)?;
                    return self.printer_text(operand, erased);
                }
                continue;
            };
            if self.hierarchy.overridden(ty, &key)
                && method
                    .targets
                    .iter()
                    .any(|target| !self.parameters_declared_by(target.declaration).is_empty())
            {
                return self.call_primitive_descriptor(
                    site,
                    operand,
                    value,
                    method_hint(member),
                    methods.len() - index == 1,
                );
            }
            let Some(returns) = self.member_returns(ty, &key.key) else {
                return Err(self.unsupported(
                    operand,
                    &format!("a conversion through `{member}` with an unrepresented result"),
                ));
            };
            let result = self.call_primitive_method(site, operand, (value, ty), &key, returns)?;
            let result_type = self.member_return_type(ty, &key.key);
            match result_type.and_then(|ty| self.answers_a_primitive(ty)) {
                Some(true) => {
                    let absent = result_type.map_or(super::Absent::Impossible, |ty| {
                        super::absent_of_result(self.snapshot, ty)
                    });
                    if absent != super::Absent::Impossible
                        && self.values[result.0 as usize].ty.holds_a_pointer()
                    {
                        return Ok(self.push(
                            OpKind::Erase {
                                value: result,
                                absent,
                                slots: super::Absent::Impossible,
                            },
                            HirType::Erased,
                            self.origin(operand),
                        ));
                    }
                    return Ok(result);
                }
                Some(false) => {}
                None => {
                    return self.primitive_or_next(
                        site,
                        operand,
                        (value, ty, result),
                        &methods[index + 1..],
                    );
                }
            }
        }
        self.failed_primitive_conversion(site)
    }

    fn call_primitive_method(
        &mut self,
        site: NodeId,
        operand: NodeId,
        (receiver, ty): (ValueId, TypeId),
        key: &MemberKey,
        returns: HirType,
    ) -> Result<ValueId, Diagnostic> {
        let (callee, raises) = self.implicit_method(site, ty, key)?;
        let mut args = vec![receiver];
        if let Some(declaration) = self
            .hierarchy
            .declaring(ty, key)
            .and_then(|owner| self.member_declaration(owner, &key.key))
            .map(|declaration| self.implementation_of(declaration))
            && !self.parameters_declared_by(declaration).is_empty()
        {
            args.extend(self.lower_implicit_arguments(site, declaration, receiver)?);
        }
        let origin = self.origin(operand);
        let absent = matches!(returns, HirType::Void | HirType::Never);
        let result = self.push(
            OpKind::Call {
                callee,
                args,
                frame: None,
            },
            returns,
            origin.clone(),
        );
        if raises {
            self.implicit_raise_test(site, &origin)?;
        }
        if absent {
            return Ok(self.push(OpKind::ConstUndefined, HirType::Erased, origin));
        }
        Ok(result)
    }

    fn primitive_or_next(
        &mut self,
        site: NodeId,
        operand: NodeId,
        (receiver, ty, result): (ValueId, TypeId, ValueId),
        remaining: &[&str],
    ) -> Result<ValueId, Diagnostic> {
        let result = self.coerce(result, &HirType::Erased, operand)?;
        let origin = self.origin(operand);
        let tag = self.push(OpKind::TagOf { value: result }, I32, origin.clone());
        let next = self.new_block();
        let done = self.new_block();
        let answer = self.push_block_param(done, HirType::Erased, origin.clone());
        let primitive = self.new_block();
        self.branch_on_an_object_tag(tag, next, primitive, &origin);
        self.switch_to(primitive);
        self.terminate(Terminator::Jump {
            target: done,
            args: vec![result],
        });
        self.switch_to(next);
        let other = self.typed_to_primitive(site, operand, (receiver, ty), remaining)?;
        let other = self.coerce(other, &HirType::Erased, operand)?;
        self.terminate(Terminator::Jump {
            target: done,
            args: vec![other],
        });
        self.switch_to(done);
        Ok(answer)
    }

    pub(super) fn descriptor_to_primitive(
        &mut self,
        site: NodeId,
        operand: NodeId,
        value: ValueId,
        hint: PrimitiveHint,
    ) -> Result<ValueId, Diagnostic> {
        self.call_primitive_descriptor(site, operand, value, hint, false)
    }

    fn call_primitive_descriptor(
        &mut self,
        site: NodeId,
        operand: NodeId,
        value: ValueId,
        hint: PrimitiveHint,
        only: bool,
    ) -> Result<ValueId, Diagnostic> {
        let source = self.through_assertions(operand);
        let can_call_indirectly = self.check_descriptor_conversion(operand, hint)?;
        let value = self.coerce_from(value, &HirType::Erased, site, source)?;
        let origin = self.origin(operand);
        let hint = hint as i128 | (i128::from(only) << 2);
        let hint = self.push(OpKind::ConstInt(hint), I32, origin.clone());
        let answer = self.runtime_call(
            "nts_to_primitive",
            vec![value, hint],
            HirType::Erased,
            origin.clone(),
        );
        let entries = if can_call_indirectly {
            None
        } else {
            Some(self.primitive_raises())
        };
        self.implicit_print_raise_test(site, &origin, entries, answer)?;
        let tag = self.push(OpKind::TagOf { value: answer }, I32, origin.clone());
        let failed = self.new_block();
        let done = self.new_block();
        self.branch_on_an_object_tag(tag, failed, done, &origin);
        self.switch_to(failed);
        self.throw_provided_error(
            site,
            "TypeError",
            "Cannot convert object to primitive value",
        )?;
        if !self.is_terminated() {
            self.terminate(Terminator::Unreachable);
        }
        self.switch_to(done);
        self.guard_primitive_text(site, answer, tag, &origin)?;
        Ok(answer)
    }

    pub(super) fn check_descriptor_conversion(
        &mut self,
        operand: NodeId,
        hint: PrimitiveHint,
    ) -> Result<bool, Diagnostic> {
        let source = self.through_assertions(operand);
        if let Some(&ty) = self.snapshot.node_types.get(&source) {
            self.require_ordinary_primitive_conversion(operand, ty)?;
        }
        if hint != PrimitiveHint::Number && self.date_representation_source(source).is_some() {
            return Err(self.unsupported(operand, "a Date conversion that needs its text provider"));
        }
        let can_call_indirectly = self.value_of.indirect_calls || self.printers.indirect_calls;
        if can_call_indirectly
            && (self.raises || !self.exits.is_empty())
            && !self.hierarchy.closures_carry
        {
            return Err(self.unsupported(
                operand,
                "an ordinary conversion through a stored hook whose exception cannot be carried",
            ));
        }
        Ok(can_call_indirectly)
    }

    fn guard_primitive_text(
        &mut self,
        site: NodeId,
        value: ValueId,
        tag: ValueId,
        origin: &Origin,
    ) -> Result<(), Diagnostic> {
        let is_text = self.compare_tag(tag, super::BinOp::Eq, crate::hir::tags::STRING, origin);
        let text = self.new_block();
        let done = self.new_block();
        self.branch_empty(is_text, text, done);
        self.switch_to(text);
        let text = self.push(
            OpKind::unerase(value),
            HirType::Managed(ManagedType::String),
            origin.clone(),
        );
        self.guard_refusal(site, text)?;
        self.terminate(Terminator::Jump {
            target: done,
            args: Vec::new(),
        });
        self.switch_to(done);
        Ok(())
    }

    fn primitive_raises(&self) -> std::sync::Arc<[String]> {
        let printer = self
            .printers
            .raising_entries(&self.printers.for_erased(), self.throwing);
        let value_of = self
            .value_of
            .raising_entries(&self.value_of.for_erased(), self.throwing);
        if printer.is_empty() {
            return value_of;
        }
        if value_of.is_empty() {
            return printer;
        }
        printer
            .iter()
            .chain(value_of.iter())
            .cloned()
            .collect::<Vec<_>>()
            .into()
    }

    fn failed_primitive_conversion(&mut self, site: NodeId) -> Result<ValueId, Diagnostic> {
        self.throw_provided_error(
            site,
            "TypeError",
            "Cannot convert object to primitive value",
        )?;
        let unreachable = self.new_block();
        self.switch_to(unreachable);
        Ok(self.push(OpKind::ConstUndefined, HirType::Erased, self.origin(site)))
    }

    pub(super) fn require_ordinary_primitive_conversion(
        &self,
        operand: NodeId,
        ty: TypeId,
    ) -> Result<(), Diagnostic> {
        if !self.declares_to_primitive(ty) {
            return Ok(());
        }
        Err(self.unsupported(
            operand,
            "a conversion to a primitive of an object whose type declares \
             `Symbol.toPrimitive` (see #585)",
        ))
    }

    fn declares_to_primitive(&self, ty: TypeId) -> bool {
        let Some(record) = self.snapshot.types.get(ty.0 as usize) else {
            return false;
        };
        if let TypeKind::Union(parts) = &record.kind {
            return parts.iter().any(|&part| self.declares_to_primitive(part));
        }
        self.well_known_property_key(ty, nts_semantic_schema::WellKnownSymbol::ToPrimitive)
            .is_some()
    }

    /// An erased const alias still holds the representation of its initializer.
    pub(super) fn date_representation_source(&self, source: NodeId) -> Option<NodeId> {
        let mut source = self.through_assertions(source);
        let mut visited = rustc_hash::FxHashSet::default();
        while visited.insert(source) {
            if self.type_of(source) == Some(HirType::Managed(ManagedType::Date)) {
                return Some(source);
            }
            let Some(symbol) = self.node(source).symbol else {
                break;
            };
            if !self.immutable_binding(symbol.0) {
                break;
            }
            let [declaration] = self.snapshot.symbols[symbol.0 as usize]
                .declarations
                .as_slice()
            else {
                break;
            };
            let Some([_, _, _, Some(initializer)]) = self.child_slots::<4>(*declaration) else {
                break;
            };
            if self.kind_of(*declaration) != Some(syntax::VARIABLE_DECLARATION) {
                break;
            }
            source = self.through_assertions(initializer);
        }
        None
    }

    /// Whether every value of `ty` is a primitive (`Some(true)`), every one an
    /// object (`Some(false)`), or the type does not say.
    ///
    /// A symbol is primitive. The operation consuming it chooses whether
    /// its own coercion throws or accepts the symbol.
    fn answers_a_primitive(&self, ty: TypeId) -> Option<bool> {
        if self.is_the_object_type(ty) {
            return Some(false);
        }
        match &self.snapshot.types.get(ty.0 as usize)?.kind {
            TypeKind::Union(parts) => {
                let mut answers = parts.iter().map(|part| self.answers_a_primitive(*part));
                let first = answers.next()??;
                answers.all(|answer| answer == Some(first)).then_some(first)
            }
            TypeKind::Boolean
            | TypeKind::Symbol
            | TypeKind::UniqueSymbol
            | TypeKind::Number
            | TypeKind::BigInt
            | TypeKind::String
            | TypeKind::Literal(_)
            | TypeKind::TemplateLiteral { .. }
            | TypeKind::Null
            | TypeKind::Undefined
            | TypeKind::Void => Some(true),
            TypeKind::Object { .. }
            | TypeKind::Array(_)
            | TypeKind::Tuple(_)
            | TypeKind::Function(_) => Some(false),
            _ => None,
        }
    }
}
