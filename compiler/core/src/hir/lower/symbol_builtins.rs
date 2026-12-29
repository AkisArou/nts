//! Lower Symbol values, registry operations, and their methods, and the
//! `TypeError` an operator's implicit conversion of a symbol is.

use super::{
    Callee, Diagnostic, FuncBuilder, HirType, ManagedType, NodeData, NodeId, OpKind, Terminator,
    ValueId, syntax,
};

/// What an operator at `at` converts a symbol operand to, where it has one:
/// `"number"` or `"string"`. Every such conversion is a `TypeError` whatever
/// the symbol, so this is one fact for the lowering
/// ([`FuncBuilder::throw_conversion_of_a_symbol`]) and for the analysis that
/// decides which handler can catch it.
///
/// - **A binary operator that is not an equality** applies `ToPrimitive` and
///   then `ToNumeric` or `ToString` to both operands (13.15.3, 7.2.13): the
///   relational, arithmetic, shift and bitwise operators, and `+`, which
///   converts to a string when either side is one.
/// - **Unary `+`, `-` and `~`** apply `ToNumber` or `ToNumeric`.
///
/// Read from the checker's operand types, so a symbol held erased takes the
/// tag dispatch its conversion already has.
pub(super) fn a_symbol_conversion(probe: &FuncBuilder<'_>, at: NodeId) -> Option<&'static str> {
    let is_symbol =
        |node: &NodeId| probe.type_of(*node) == Some(HirType::Managed(ManagedType::Symbol));
    let children = probe.children(at);
    match probe.kind_of(at)? {
        syntax::BINARY_EXPRESSION => {
            let [lhs, operator, rhs] = children.as_slice() else {
                return None;
            };
            let token = probe.kind_of(*operator)?;
            if !converts_its_operands(token) || !(is_symbol(lhs) || is_symbol(rhs)) {
                return None;
            }
            let string =
                |node: &NodeId| probe.type_of(*node) == Some(HirType::Managed(ManagedType::String));
            Some(
                if token == syntax::PLUS_TOKEN && (string(lhs) || string(rhs)) {
                    "string"
                } else {
                    "number"
                },
            )
        }
        syntax::PREFIX_UNARY_EXPRESSION => {
            let NodeData::Children { small, .. } = probe.node(at).data else {
                return None;
            };
            let [operand] = children.as_slice() else {
                return None;
            };
            let numeric = matches!(
                small & syntax::prefix_operator::MASK,
                syntax::prefix_operator::PLUS
                    | syntax::prefix_operator::MINUS
                    | syntax::prefix_operator::TILDE
            );
            (numeric && is_symbol(operand)).then_some("number")
        }
        _ => None,
    }
}

/// The binary operators whose operands are converted to primitives, numbers
/// or strings: everything but equality, the logical operators, `in`,
/// `instanceof`, `,`, `??` and the assignments.
const fn converts_its_operands(token: u16) -> bool {
    matches!(
        token,
        syntax::LESS_THAN_TOKEN
            | syntax::LESS_THAN_EQUALS_TOKEN
            | syntax::GREATER_THAN_TOKEN
            | syntax::GREATER_THAN_EQUALS_TOKEN
            | syntax::PLUS_TOKEN
            | syntax::MINUS_TOKEN
            | syntax::ASTERISK_TOKEN
            | syntax::SLASH_TOKEN
            | syntax::PERCENT_TOKEN
            | syntax::ASTERISK_ASTERISK_TOKEN
            | syntax::AMPERSAND_TOKEN
            | syntax::BAR_TOKEN
            | syntax::CARET_TOKEN
            | syntax::LESS_THAN_LESS_THAN_TOKEN
            | syntax::GREATER_THAN_GREATER_THAN_TOKEN
            | syntax::GREATER_THAN_GREATER_THAN_GREATER_THAN_TOKEN
    )
}

impl FuncBuilder<'_> {
    /// `Symbol()` and `Symbol(description)`: a fresh identity every call.
    ///
    /// The description is optional and takes no part in what a symbol *is* --
    /// `Symbol("a") === Symbol("a")` is **false**, because each call allocates
    /// a cell and a symbol's identity is its address. So this is one
    /// allocation and nothing else, and the null description is the ordinary
    /// absent pointer rather than a second entry point.
    pub(super) fn lower_symbol_new(
        &mut self,
        id: NodeId,
        arguments: &[NodeId],
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(id);
        let description = match arguments {
            [] => self.push(
                OpKind::ConstNull,
                HirType::Managed(ManagedType::String),
                origin.clone(),
            ),
            [only] => {
                let value = self.lower_expression(*only)?;
                if !matches!(
                    self.values[value.0 as usize].ty,
                    HirType::Managed(ManagedType::String)
                ) {
                    return Err(self.unsupported(id, "a `Symbol` description that is not a string"));
                }
                value
            }
            _ => {
                return Err(self.unsupported(id, "a `Symbol` of more than one argument"));
            }
        };
        Ok(self.call_runtime(
            "nts_symbol_new",
            vec![description],
            HirType::Managed(ManagedType::Symbol),
            &origin,
        ))
    }

    /// `Symbol.for(key)`, which is the interning half of the feature.
    pub(super) fn lower_symbol_for(
        &mut self,
        id: NodeId,
        argument: NodeId,
    ) -> Result<ValueId, Diagnostic> {
        let key = self.lower_expression(argument)?;
        if !matches!(
            self.values[key.0 as usize].ty,
            HirType::Managed(ManagedType::String)
        ) {
            return Err(self.unsupported(id, "a `Symbol.for` key that is not a string"));
        }
        let origin = self.origin(id);
        Ok(self.call_runtime(
            "nts_symbol_for",
            vec![key],
            HirType::Managed(ManagedType::Symbol),
            &origin,
        ))
    }

    /// `Symbol.keyFor(sym)`, whose answer is a string or `undefined`.
    ///
    /// The runtime answers with a null `NtsString *` for an unregistered
    /// symbol, which is the representation `string | undefined` already has --
    /// a pointer with one absent value -- so nothing is erased here.
    pub(super) fn lower_symbol_key_for(
        &mut self,
        id: NodeId,
        argument: NodeId,
    ) -> Result<ValueId, Diagnostic> {
        let symbol = self.lower_expression(argument)?;
        if !matches!(
            self.values[symbol.0 as usize].ty,
            HirType::Managed(ManagedType::Symbol)
        ) {
            return Err(self.unsupported(id, "a `Symbol.keyFor` of something that is not a symbol"));
        }
        let origin = self.origin(id);
        Ok(self.call_runtime(
            "nts_symbol_key_for",
            vec![symbol],
            HirType::Managed(ManagedType::String),
            &origin,
        ))
    }

    /// A symbol's `description`, which is a **member read** where `String(sym)`
    /// is a conversion — the same helper family, reached from the other side of
    /// the language.
    ///
    /// The ledger row for this said `nts_symbol_description` and
    /// `nts_symbol_to_string` "exist and are tested, and nothing lowers a member
    /// access to them yet", and that was exactly true: both are in `runtime/c`,
    /// in `hir::runtime`'s table and in LLVM's signatures already. So this and
    /// [`Self::symbol_method`] are the whole of the feature — no runtime surface
    /// to add, nothing to regenerate, no backend to red-gate while it catches up.
    ///
    /// `description` is `string | undefined` and the helper returns a
    /// possibly-null `NtsString *`, which is what this compiler already means by
    /// an absent string: `null` and `undefined` are one value in a compiled
    /// program. So the representation is a nullable managed string and
    /// `d === undefined` is the null test it already lowers.
    pub(super) fn symbol_property(
        &mut self,
        id: NodeId,
        value: ValueId,
        member_name: &str,
    ) -> Result<ValueId, Diagnostic> {
        if member_name != "description" {
            return Err(self.unsupported(
                id,
                &format!(
                    "`{member_name}` on a symbol, where `description` is the one member \
                     this compiler reads"
                ),
            ));
        }
        let origin = self.origin(id);
        Ok(self.push(
            OpKind::Call {
                callee: Callee::External("nts_symbol_description".to_owned()),
                args: vec![value],
                frame: None,
            },
            HirType::Managed(ManagedType::String),
            origin,
        ))
    }

    /// `sym.toString()`, the other half of the same row.
    ///
    /// Named rather than left to fall through, because the refusal below it
    /// would read "`toString` on a symbol, which has no method table here" and
    /// a symbol *has* two methods the language defines. Saying it has no method
    /// table would send its reader to the wrong file.
    pub(super) fn symbol_method(
        &mut self,
        id: NodeId,
        receiver: ValueId,
        member: NodeId,
        arguments: &[NodeId],
    ) -> Result<ValueId, Diagnostic> {
        let name = self.literal_name(member);
        if name.as_deref() != Some("toString") {
            let what = name.unwrap_or_else(|| "a computed member".to_owned());
            return Err(self.unsupported(
                id,
                &format!(
                    "`{what}()` on a symbol, where `toString` is the one method this \
                     compiler calls"
                ),
            ));
        }
        if !arguments.is_empty() {
            return Err(self.unsupported(id, "`toString()` on a symbol with an argument"));
        }
        let origin = self.origin(id);
        Ok(self.push(
            OpKind::Call {
                callee: Callee::External("nts_symbol_to_string".to_owned()),
                args: vec![receiver],
                frame: None,
            },
            HirType::Managed(ManagedType::String),
            origin,
        ))
    }

    /// The `TypeError` an operator's conversion of a symbol is, once its
    /// operands are evaluated. What follows the throw is unreachable, and
    /// answers the zero of the expression's type only so it has a value to be.
    pub(super) fn throw_conversion_of_a_symbol(
        &mut self,
        id: NodeId,
        to: &str,
    ) -> Result<ValueId, Diagnostic> {
        let ty = self
            .type_of(id)
            .ok_or_else(|| self.unrepresentable(id, "an operator over a symbol"))?;
        self.throw_provided_error(
            id,
            "TypeError",
            &format!("Cannot convert a Symbol value to a {to}"),
        )?;
        let unreachable = self.new_block();
        if !self.is_terminated() {
            self.terminate(Terminator::Jump {
                target: unreachable,
                args: Vec::new(),
            });
        }
        self.switch_to(unreachable);
        let origin = self.origin(id);
        Ok(self.push(crate::hir::zero_of(&ty), ty, origin))
    }
}
