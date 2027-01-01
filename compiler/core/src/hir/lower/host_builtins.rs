//! Lower console inspection and timers into the supplied runtime operations.

mod format;
pub(super) use format::string_conversion_operands;

use super::{
    Absent, BinOp, Branch, Callee, Diagnostic, FuncBuilder, HirType, ManagedType, NodeId, OpKind,
    TypeKind, ValueId, syntax,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ConsoleMethod {
    Log,
    Stdout,
    Stderr,
}

impl FuncBuilder<'_> {
    /// The route of a member of the global `console` this compiler provides.
    ///
    /// The library's `console`, which nothing compiled declares. A program's
    /// own binding of that name, such as an import, is the program's.
    /// `console.trace` prints a stack, and `console.table` and `console.dir`
    /// inspect structure, so they stay refused.
    pub(super) fn console_method(&self, callee: NodeId) -> Option<ConsoleMethod> {
        let (global, member) = self.builtin_global_member(callee)?;
        if global.name != "console" {
            return None;
        }
        match member.as_str() {
            "log" => Some(ConsoleMethod::Log),
            "info" | "debug" => Some(ConsoleMethod::Stdout),
            "error" | "warn" => Some(ConsoleMethod::Stderr),
            _ => None,
        }
    }

    /// `console.log(a, b)`: each argument spelled as node's `util.inspect`
    /// spells it at the top level, joined by a space, and written with a
    /// newline by `nts_console_write`.
    ///
    /// The spelling is `String(v)` with two corrections, `-0` and `10n`.
    /// An aggregate uses the inspection walk for its layout. Directives are
    /// planned from the first argument when there are operands to substitute.
    ///
    /// Written with the program's other output in the order it happens, and
    /// with no promise about output the program makes some other way, such as
    /// a C `printf` holding its own buffer.
    pub(super) fn lower_console(
        &mut self,
        id: NodeId,
        arguments: &[NodeId],
        method: ConsoleMethod,
    ) -> Result<ValueId, Diagnostic> {
        let inspect = method == ConsoleMethod::Log;
        if inspect && let Some(line) = self.lower_console_format(id, arguments)? {
            return Ok(self.write_console_line(id, method, line));
        }
        let text = HirType::Managed(ManagedType::String);
        let walk_arguments = inspect && arguments.len() > 1 && self.console_walks(arguments);
        if arguments.len() > 1
            && let Some(first) = arguments.first()
            && self.may_format(*first, walk_arguments)
        {
            return Err(self.unsupported(
                *first,
                "a first argument of `console.log` that can hold a `%` directive, which node substitutes from the arguments after it",
            ));
        }
        // Inspect after evaluating all arguments: a later one may mutate an
        // object supplied earlier. Keep the scalar path's ordinary lowering.
        let evaluated = if walk_arguments {
            Some(
                arguments
                    .iter()
                    .map(|&argument| self.console_operand(argument, inspect))
                    .collect::<Result<Vec<_>, _>>()?,
            )
        } else {
            None
        };
        let mut line = None;
        for (at, argument) in arguments.iter().enumerate() {
            let (value, spelled) = match &evaluated {
                Some(evaluated) => evaluated[at],
                None => self.console_operand(*argument, inspect)?,
            };
            let spelled = if spelled {
                value
            } else {
                self.console_top(*argument, value, inspect)?
            };
            if at > 0 {
                let origin = self.origin(*argument);
                let space = self.push(OpKind::ConstString(" ".into()), text.clone(), origin);
                line = Some(self.checked_join(*argument, line, space)?);
            }
            line = Some(self.checked_join(*argument, line, spelled)?);
        }
        let origin = self.origin(id);
        let line = match line {
            Some(line) => line,
            None => self.push(OpKind::ConstString("".into()), text, origin.clone()),
        };
        Ok(self.write_console_line(id, method, line))
    }

    fn console_top(
        &mut self,
        argument: NodeId,
        value: ValueId,
        inspect: bool,
    ) -> Result<ValueId, Diagnostic> {
        if inspect && let Some(formatted) = self.inspect_aggregate(argument, value) {
            return formatted;
        }
        self.inspected(argument, value)
    }

    fn write_console_line(&mut self, id: NodeId, method: ConsoleMethod, line: ValueId) -> ValueId {
        let origin = self.origin(id);
        let stream = self.push(
            OpKind::ConstBool(method == ConsoleMethod::Stderr),
            HirType::Bool,
            origin.clone(),
        );
        self.runtime_call(
            "nts_console_write",
            vec![line, stream],
            HirType::Void,
            origin,
        )
    }

    /// A written absence has its spelling already. Every other argument keeps
    /// its value until inspection starts.
    fn console_operand(
        &mut self,
        argument: NodeId,
        inspect: bool,
    ) -> Result<(ValueId, bool), Diagnostic> {
        if self.kind_of(argument) == Some(syntax::SPREAD_ELEMENT) {
            return Err(self.unsupported(argument, "a spread argument of `console.log`"));
        }
        let written = if inspect {
            nts_semantic_schema::walk::through_value_wrappers(self.snapshot, argument)
                .unwrap_or(argument)
        } else {
            argument
        };
        if let Some(absent) = self.absence_written_at(written) {
            let word = if absent == crate::hir::tags::NULL {
                "null"
            } else {
                "undefined"
            };
            let spelling = self.push(
                OpKind::ConstString(word.into()),
                HirType::Managed(ManagedType::String),
                self.origin(argument),
            );
            return Ok((spelling, true));
        }
        Ok((self.lower_expression(argument)?, false))
    }

    /// Whether a first argument of `console.log` could hold a `%` directive:
    /// a literal that has one, a template with one in its text or in a
    /// substitution that could hold one, or a value whose type admits a
    /// string that is not a literal without one.
    fn may_format(&self, node: NodeId, inspect: bool) -> bool {
        match self.kind_of(node) {
            Some(
                syntax::STRING_LITERAL
                | syntax::NO_SUBSTITUTION_TEMPLATE_LITERAL
                | syntax::TEMPLATE_HEAD
                | syntax::TEMPLATE_MIDDLE
                | syntax::TEMPLATE_TAIL,
            ) => {
                return self
                    .node(node)
                    .text
                    .as_ref()
                    .and_then(|text| text.as_utf8())
                    .is_some_and(|written| written.contains('%'));
            }
            Some(
                syntax::TEMPLATE_EXPRESSION
                | syntax::TEMPLATE_SPAN
                | syntax::PARENTHESIZED_EXPRESSION,
            ) => {
                return self
                    .children(node)
                    .into_iter()
                    .any(|part| self.may_format(part, inspect));
            }
            _ => {}
        }
        let Some(ty) = self.snapshot.node_types.get(&node) else {
            return true;
        };
        let members = match self
            .snapshot
            .types
            .get(ty.0 as usize)
            .map(|record| &record.kind)
        {
            Some(TypeKind::Union(members)) => members.clone(),
            _ => vec![*ty],
        };
        members.iter().any(|member| {
            match self
                .snapshot
                .types
                .get(member.0 as usize)
                .map(|record| &record.kind)
            {
                Some(TypeKind::Literal(nts_semantic_schema::LiteralValue::String(value))) => {
                    value.encode_utf16().any(|unit| unit == u16::from(b'%'))
                }
                Some(
                    TypeKind::Object { .. }
                    | TypeKind::Array(_)
                    | TypeKind::Tuple(_)
                    | TypeKind::Function(_),
                ) => !inspect,
                Some(TypeKind::Structured) if inspect => !matches!(
                    self.represent(*member),
                    Some(HirType::Managed(
                        ManagedType::Array(_)
                            | ManagedType::Buffer
                            | ManagedType::Date
                            | ManagedType::Map(..)
                            | ManagedType::RegExp
                            | ManagedType::Set(_)
                            | ManagedType::Table(..)
                            | ManagedType::View(_)
                    ))
                ),
                Some(
                    TypeKind::Number
                    | TypeKind::Boolean
                    | TypeKind::BigInt
                    | TypeKind::Null
                    | TypeKind::Undefined
                    | TypeKind::Void
                    | TypeKind::Symbol
                    | TypeKind::UniqueSymbol
                    | TypeKind::Literal(_),
                ) => false,
                _ => true,
            }
        })
    }

    /// One argument of `console.log`, spelled as node's `util.inspect`
    /// spells it at the top level: a string as itself, and a primitive as
    /// `String` spells it, except that negative zero is `-0` and a bigint
    /// ends in `n`.
    #[expect(clippy::too_many_lines, reason = "over 100 lines once formatted")]
    pub(super) fn inspected(
        &mut self,
        from: NodeId,
        value: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let text = HirType::Managed(ManagedType::String);
        // `undefined` is spelled by what it is, not by the type it was given:
        // `void expr` takes its context's type (`lower_void`), so as the first
        // argument of a `log(message: string, ...)` it is a string-typed
        // constant, and no arm below would read it as `undefined`.
        if matches!(self.values[value.0 as usize].kind, OpKind::ConstUndefined)
            || self.values[value.0 as usize].ty == HirType::Void
        {
            let origin = self.origin(from);
            return Ok(self.push(OpKind::ConstString("undefined".into()), text, origin));
        }
        match self.values[value.0 as usize].ty {
            HirType::Float { .. } => {
                let spelled = self.as_string(from, value)?;
                let origin = self.origin(from);
                let zero = self.push(OpKind::ConstFloat(0.0), HirType::NUMBER, origin.clone());
                let one = self.push(OpKind::ConstFloat(1.0), HirType::NUMBER, origin.clone());
                let minus = self.push(
                    OpKind::ConstString("-0".into()),
                    text.clone(),
                    origin.clone(),
                );
                // `x === 0`, then which zero by its reciprocal's sign: `1/x`
                // alone is `-Infinity` for a subnormal too.
                let is_zero = self.push(
                    OpKind::Binary {
                        op: BinOp::Eq,
                        lhs: value,
                        rhs: zero,
                    },
                    HirType::Bool,
                    origin.clone(),
                );
                let inverse = self.push(
                    OpKind::Binary {
                        op: BinOp::Div,
                        lhs: one,
                        rhs: value,
                    },
                    HirType::NUMBER,
                    origin.clone(),
                );
                let negative = self.push(
                    OpKind::Binary {
                        op: BinOp::Lt,
                        lhs: inverse,
                        rhs: zero,
                    },
                    HirType::Bool,
                    origin,
                );
                let zero_spelled = self.lower_branching_value_at(
                    from,
                    text.clone(),
                    negative,
                    Branch::Value(minus),
                    Branch::Value(spelled),
                )?;
                self.lower_branching_value_at(
                    from,
                    text,
                    is_zero,
                    Branch::Value(zero_spelled),
                    Branch::Value(spelled),
                )
            }
            HirType::BigInt => {
                let spelled = self.as_string(from, value)?;
                let origin = self.origin(from);
                let suffix = self.push(OpKind::ConstString("n".into()), text.clone(), origin);
                self.checked_join(from, Some(spelled), suffix)
            }
            HirType::Erased if self.spells_itself(from) => {
                let origin = self.origin(from);
                Ok(self.runtime_call("nts_value_inspect", vec![value], text, origin))
            }
            // **An `unknown` erased right here from a primitive is that
            // primitive.** `const value: unknown = n; console.log(value)` is an
            // `Erase` of a number in this function: what node prints is decided
            // by the operand, which is known. Only where the erase carries no
            // absence -- one that can be `null` or `undefined` is the runtime's
            // question again -- and only for what the arms below spell.
            HirType::Erased
                if let OpKind::Erase {
                    value: inner,
                    absent: Absent::Impossible,
                    ..
                } = self.values[value.0 as usize].kind
                    && matches!(
                        self.values[inner.0 as usize].ty,
                        HirType::Float { .. }
                            | HirType::Int { .. }
                            | HirType::Bool
                            | HirType::BigInt
                            | HirType::Managed(ManagedType::String | ManagedType::Symbol)
                    ) =>
            {
                self.inspected(from, inner)
            }

            HirType::Int { .. }
            | HirType::Bool
            | HirType::Managed(ManagedType::String | ManagedType::Symbol) => {
                self.as_string(from, value)
            }
            _ => {
                let named = self.describe_node(from);
                Err(self.unsupported(
                    from,
                    &format!(
                        "`console.log` of {named}, which node prints by inspecting its structure"
                    ),
                ))
            }
        }
    }

    /// `setTimeout(fn, ms)` and `setInterval(fn, ms)`.
    ///
    /// A *capability* over the host's `post_delayed` rather than part of the
    /// host contract, so both hosts have it and neither implements it -- which
    /// is what makes a `setTimeout` ordering testable against node, because the
    /// deterministic host runs the same code the libuv one does.
    ///
    /// The callback is a closure, and a closure in this compiler is an object
    /// with a method table, so the runtime is handed the object *and* the slot
    /// its call occupies. One slot serves every closure: what makes that safe
    /// is that the caller spells the signature, and a timer callback has one.
    pub(super) fn lower_set_timer(
        &mut self,
        id: NodeId,
        arguments: &[NodeId],
        repeating: bool,
    ) -> Result<ValueId, Diagnostic> {
        let (callback, delay) = match arguments {
            [callback] => (*callback, None),
            [callback, delay] => (*callback, Some(*delay)),
            // `setTimeout(fn, ms, a, b)` forwards the extra arguments to the
            // callback. That is a different shape rather than a longer one:
            // the callback's signature stops being "takes nothing", and the
            // arguments have to outlive the call in something.
            _ => return Err(self.unsupported(id, "a timer that forwards arguments")),
        };
        let returns = self.type_of(id).unwrap_or(HirType::Void);
        let node_provider = self.snapshot.node_timers.filter(|provider| {
            self.snapshot
                .node_types
                .get(&id)
                .is_some_and(|ty| self.snapshot.is_node_timeout(*ty))
                && returns == HirType::Managed(ManagedType::Object(provider.timeout))
        });
        if node_provider.is_none()
            && !matches!(returns, HirType::Float { .. } | HirType::Int { .. })
        {
            return Err(self.unsupported(id, "a timer whose id is not a number"));
        }
        let closure = self.lower_expression(callback)?;
        if !matches!(
            self.values[closure.0 as usize].ty,
            HirType::Managed(ManagedType::Object(_))
        ) {
            return Err(self.unsupported(id, "a timer callback that is not a function"));
        }
        let origin = self.origin(id);
        let numeric_slot = if node_provider.is_none() {
            let Some(slot) = self.hierarchy.closure_slot else {
                return Err(self.unsupported(id, "a timer in a program with no closures"));
            };
            Some(self.push(OpKind::DispatchSlot(slot), HirType::NUMBER, origin.clone()))
        } else {
            None
        };
        let delay = match delay {
            Some(node) => self.lower_expression(node)?,
            // `setTimeout(fn)` is `setTimeout(fn, 0)`.
            None => self.push(OpKind::ConstFloat(0.0), HirType::NUMBER, origin.clone()),
        };
        let repeating = self.push(OpKind::ConstBool(repeating), HirType::Bool, origin.clone());
        if let Some(provider) = node_provider {
            return self.call_node_timer(id, provider.schedule, vec![closure, delay, repeating]);
        }
        Ok(self.runtime_call(
            "nts_set_timeout",
            vec![
                closure,
                numeric_slot.expect("numeric timer has a closure slot"),
                delay,
                repeating,
            ],
            returns,
            origin,
        ))
    }

    /// `queueMicrotask(fn)`: the closure as a job of the queue promise
    /// reactions run from, in the order the program queues them.
    pub(super) fn lower_queue_microtask(
        &mut self,
        id: NodeId,
        arguments: &[NodeId],
    ) -> Result<ValueId, Diagnostic> {
        let [callback] = arguments else {
            return Err(self.unsupported(id, "a `queueMicrotask` of other than one callback"));
        };
        let closure = self.lower_expression(*callback)?;
        let Some(slot) = self.hierarchy.closure_slot.filter(|_| {
            matches!(
                self.values[closure.0 as usize].ty,
                HirType::Managed(ManagedType::Object(_))
            )
        }) else {
            return Err(self.unsupported(id, "a `queueMicrotask` callback that is not a function"));
        };
        let origin = self.origin(id);
        let slot = self.push(OpKind::DispatchSlot(slot), HirType::NUMBER, origin.clone());
        Ok(self.runtime_call(
            "nts_enqueue_job",
            vec![closure, slot],
            HirType::Void,
            origin,
        ))
    }

    /// `clearTimeout(id)` and `clearInterval(id)`, which are one operation.
    ///
    /// Clearing a timer that already fired is legal and does nothing, so this
    /// needs no test for whether the id is live -- the host's table knows, and
    /// it is the only thing that can.
    pub(super) fn lower_clear_timer(
        &mut self,
        id: NodeId,
        arguments: &[NodeId],
    ) -> Result<ValueId, Diagnostic> {
        let [timer] = arguments else {
            // `clearTimeout()` with no argument is legal and does nothing, but
            // it is also never what a program means.
            return Err(self.unsupported(id, "a `clearTimeout` with no timer"));
        };
        let timer = self.lower_expression(*timer)?;
        if let Some(provider) = self.snapshot.node_timers
            && self.values[timer.0 as usize].ty
                == HirType::Managed(ManagedType::Object(provider.timeout))
        {
            return self.call_node_timer(id, provider.cancel, vec![timer]);
        }
        let origin = self.origin(id);
        Ok(self.runtime_call("nts_clear_timeout", vec![timer], HirType::Void, origin))
    }

    fn call_node_timer(
        &mut self,
        id: NodeId,
        declaration: NodeId,
        arguments: Vec<ValueId>,
    ) -> Result<ValueId, Diagnostic> {
        let name = self.emitted_callee_name(Some(declaration), id)?;
        self.finish_call(
            id,
            Callee::Direct(name),
            arguments,
            Vec::new(),
            Some(declaration),
        )
    }
}
