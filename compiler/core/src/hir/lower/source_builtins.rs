//! Calls from a checked builtin surface into an ordinary source function.

use super::{
    Callee, Diagnostic, FuncBuilder, HirType, ManagedType, NodeId, OpKind, ValueId,
    numeric_arguments::Undefined, syntax,
};

/// Keep the checker's overload on the captured snapshot. In the lowering
/// view, call-graph and exception analyses need the selected implementation.
pub(super) fn rebind_calls(snapshot: &mut nts_semantic_schema::SemanticSnapshot) {
    for (&site, binding) in &snapshot.source_builtin_calls {
        if let Some(target) = snapshot.call_targets.get_mut(&site) {
            target.callee = Some(binding.function);
        }
    }
}

impl FuncBuilder<'_> {
    fn source_builtin_receiver(&mut self, call: NodeId, receiver: ValueId) -> ValueId {
        if self.values[receiver.0 as usize].ty == HirType::Managed(ManagedType::Date) {
            let origin = self.origin(call);
            return self.call_runtime("nts_date_value", vec![receiver], HirType::NUMBER, &origin);
        }
        receiver
    }

    pub(super) fn lower_source_builtin_call(
        &mut self,
        call: NodeId,
        receiver: Option<ValueId>,
        function: NodeId,
        arguments: &[NodeId],
    ) -> Result<ValueId, Diagnostic> {
        let name = self.emitted_callee_name(Some(function), call)?;
        let name = format!("{name}{}", self.raising_suffix_of(call));
        let parameters: Vec<_> = self
            .children(function)
            .into_iter()
            .filter(|child| self.kind_of(*child) == Some(syntax::PARAMETER))
            .collect();
        // Evaluate even arguments that the builtin ignores. A spread requires
        // dynamic arity and cannot use this fixed source entry.
        let evaluated = arguments
            .iter()
            .map(|&argument| {
                if self.kind_of(argument) == Some(syntax::SPREAD_ELEMENT) {
                    return Err(self.unsupported(argument, "a spread argument to a source builtin"));
                }
                self.lower_expression(argument)
            })
            .collect::<Result<Vec<_>, _>>()?;
        // The builtin reads its receiver after the argument expressions have
        // run, before it converts the resulting values.
        let mut values = Vec::with_capacity(parameters.len());
        let remaining = if let Some(receiver) = receiver {
            let Some((first, rest)) = parameters.split_first() else {
                return Err(self.unsupported(call, "a source builtin with no receiver parameter"));
            };
            let ty = self.source_builtin_parameter(call, *first)?;
            let receiver = self.source_builtin_receiver(call, receiver);
            values.push(self.coerce(receiver, &ty, call)?);
            rest
        } else {
            &parameters
        };
        for ((&argument, value), &parameter) in arguments.iter().zip(evaluated).zip(remaining) {
            let ty = self.source_builtin_parameter(call, parameter)?;
            let value = if ty == HirType::NUMBER {
                self.convert_builtin_number((call, argument), value, Undefined::ToNumber)?
            } else {
                value
            };
            values.push(self.coerce(value, &ty, argument)?);
        }
        for &parameter in remaining.iter().skip(arguments.len()) {
            let ty = self.source_builtin_parameter(call, parameter)?;
            let value = if let Some(default) = self.default_of(parameter) {
                self.lower_expecting(default, &ty)?
            } else if ty == HirType::NUMBER {
                let origin = self.origin(call);
                self.push(OpKind::ConstFloat(f64::NAN), HirType::NUMBER, origin)
            } else {
                return Err(self.unsupported(call, "a missing argument to a source builtin"));
            };
            values.push(self.coerce(value, &ty, call)?);
        }
        self.finish_call(
            call,
            Callee::Direct(name),
            values,
            Vec::new(),
            Some(function),
        )
    }

    fn source_builtin_parameter(
        &self,
        call: NodeId,
        parameter: NodeId,
    ) -> Result<HirType, Diagnostic> {
        self.type_of(parameter).ok_or_else(|| {
            self.unsupported(call, "a source builtin parameter of unrepresentable type")
        })
    }
}
