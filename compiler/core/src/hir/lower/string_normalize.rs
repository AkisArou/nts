//! `String.prototype.normalize`, on the tables `compiler/unicode` generates.
//!
//! A form written as a constant calls that form's helper, so a program that
//! names only NFC or NFD carries only the canonical tables. Any other form is
//! converted as `ToString` converts it, named at run time, and checked here:
//! the runtime never raises, so the `RangeError` an unknown name owes is thrown
//! by the lowering, around a call that only answers which form it was.

use super::{
    BinOp, Callee, Diagnostic, FuncBuilder, HirType, ManagedType, MethodsOf, NodeId, OpKind,
    Origin, Terminator, ValueId,
};

/// The four names `normalize` accepts, by the runtime's form number.
const FORMS: [(&str, &str); 4] = [
    ("NFC", "nts_str_normalize_nfc"),
    ("NFD", "nts_str_normalize_nfd"),
    ("NFKC", "nts_str_normalize_nfkc"),
    ("NFKD", "nts_str_normalize_nfkd"),
];

/// `ToString` of a symbol form, in V8's words.
const SYMBOL_FORM: &str = "Cannot convert a Symbol value to a string";

/// V8's message, which test262 does not fix and node prints.
const UNKNOWN_FORM: &str = "The normalization form should be one of NFC, NFD, NFKC, NFKD.";

impl FuncBuilder<'_> {
    /// `s.normalize(form)`.
    ///
    /// ECMA-262 `String.prototype.normalize`: an absent or `undefined` form is
    /// `"NFC"`; any other is `ToString(form)`, which throws a `TypeError` for
    /// a symbol, and a name other than the four is a `RangeError`.
    pub(super) fn lower_string_normalize(
        &mut self,
        id: NodeId,
        receiver: ValueId,
        arguments: &[NodeId],
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(id);
        let Some(&argument) = arguments.first() else {
            return Ok(self.normalize_as(receiver, FORMS[0].1, &origin));
        };
        // Later arguments are evaluated and ignored, as a call's are.
        let mut args = vec![receiver];
        self.lower_method_arguments(id, (MethodsOf::String, "normalize"), arguments, &mut args)?;
        let form = args[1];
        let form = match &self.values[form.0 as usize].kind {
            OpKind::ConstUndefined => return Ok(self.normalize_as(receiver, FORMS[0].1, &origin)),
            // `ToString(null)`, which no form is named: the check below throws.
            OpKind::ConstNull => {
                let null = self.push(
                    OpKind::ConstString("null".into()),
                    HirType::Managed(ManagedType::String),
                    origin,
                );
                return self.normalize_by_name(id, receiver, null);
            }
            OpKind::ConstString(text) => {
                if let Some((_, helper)) =
                    FORMS.iter().find(|(name, _)| text.as_utf8() == Some(*name))
                {
                    return Ok(self.normalize_as(receiver, helper, &origin));
                }
                form
            }
            _ => form,
        };
        let name = self.normalization_form_name(argument, form)?;
        self.normalize_by_name(id, receiver, name)
    }

    fn normalize_as(&mut self, receiver: ValueId, helper: &str, origin: &Origin) -> ValueId {
        self.push(
            OpKind::Call {
                callee: Callee::External(helper.to_owned()),
                args: vec![receiver],
                frame: None,
            },
            HirType::Managed(ManagedType::String),
            origin.clone(),
        )
    }

    /// The form's name as a string: `ToString(form)`, except that an
    /// `undefined` one is `"NFC"`.
    ///
    /// The absence is resolved first, by the form's type, whatever carries
    /// it: a `symbol | undefined` throws only when it is a symbol, and a
    /// `Form | undefined` calls `Form`'s `toString` only on a `Form`. An
    /// erased form carries its absence in its tag and is decided there.
    fn normalization_form_name(
        &mut self,
        node: NodeId,
        form: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        if self.values[form.0 as usize].ty == HirType::Erased {
            return self.erased_form_name(node, form);
        }
        let text = HirType::Managed(ManagedType::String);
        let origin = self.origin(node);
        let absent = self.absences_of(node).unwrap_or_default();
        // `ToString` of the one absence a typed form can carry: `undefined`
        // is NFC, and `null` is "null", which the check below refuses.
        let spelling = match absent.as_slice() {
            [] => return self.present_form_name(node, form),
            [crate::hir::tags::UNDEFINED] => FORMS[0].0,
            [crate::hir::tags::NULL] => "null",
            _ => {
                return Err(self.unsupported(
                    node,
                    "`normalize` with a form that may be `null` or `undefined`",
                ));
            }
        };
        let spelled = |this: &mut Self| {
            this.push(
                OpKind::ConstString(spelling.into()),
                text.clone(),
                origin.clone(),
            )
        };
        // The type is that absence and nothing else, as a call to a function
        // that returns `undefined` is: the value was evaluated, and is it.
        if self.only_absences(node) {
            return Ok(spelled(self));
        }
        let Some(condition) = self.absence_of(node, form) else {
            return self.present_form_name(node, form);
        };
        let merge = self.new_block();
        let name = self.push_block_param(merge, text.clone(), origin.clone());
        let when_absent = self.new_block();
        let when_present = self.new_block();
        self.terminate(Terminator::Branch {
            cond: condition,
            then_target: when_absent,
            then_args: Vec::new(),
            else_target: when_present,
            else_args: Vec::new(),
        });
        self.switch_to(when_absent);
        let absent_name = spelled(self);
        self.terminate(Terminator::Jump {
            target: merge,
            args: vec![absent_name],
        });
        self.switch_to(when_present);
        let present_name = self.present_form_name(node, form)?;
        if !self.is_terminated() {
            self.terminate(Terminator::Jump {
                target: merge,
                args: vec![present_name],
            });
        }
        self.switch_to(merge);
        Ok(name)
    }

    /// `ToString` of a form known to be present: a string is its name, a
    /// symbol throws, and anything else converts as `String(value)` does.
    fn present_form_name(&mut self, node: NodeId, form: ValueId) -> Result<ValueId, Diagnostic> {
        match self.values[form.0 as usize].ty.clone() {
            HirType::Managed(ManagedType::String) => Ok(form),
            HirType::Managed(ManagedType::Symbol) => {
                // What follows the throw is unreachable; it names NFC only so
                // the call has a form to be.
                self.throw_provided_error(node, "TypeError", SYMBOL_FORM)?;
                let unreachable = self.new_block();
                if !self.is_terminated() {
                    self.terminate(Terminator::Jump {
                        target: unreachable,
                        args: Vec::new(),
                    });
                }
                self.switch_to(unreachable);
                Ok(self.push(
                    OpKind::ConstString(FORMS[0].0.into()),
                    HirType::Managed(ManagedType::String),
                    self.origin(node),
                ))
            }
            _ => self.as_string(node, form),
        }
    }

    /// An erased form's name, decided by its tag: `undefined` is NFC, a
    /// symbol is `ToString`'s `TypeError`, and anything else converts as
    /// `String(value)` does -- which spells a symbol rather than throwing,
    /// so the symbol is tested first.
    fn erased_form_name(&mut self, node: NodeId, form: ValueId) -> Result<ValueId, Diagnostic> {
        let text = HirType::Managed(ManagedType::String);
        let origin = self.origin(node);
        let int = HirType::Int {
            bits: 32,
            signed: true,
        };
        let tag = self.push(OpKind::TagOf { value: form }, int.clone(), origin.clone());
        let merge = self.new_block();
        let name = self.push_block_param(merge, text.clone(), origin.clone());
        let is = |this: &mut Self, wanted: u32| {
            let wanted = this.push(
                OpKind::ConstInt(i128::from(wanted)),
                int.clone(),
                origin.clone(),
            );
            this.push(
                OpKind::Binary {
                    op: BinOp::Eq,
                    lhs: tag,
                    rhs: wanted,
                },
                HirType::Bool,
                origin.clone(),
            )
        };

        let absent = self.new_block();
        let present = self.new_block();
        let undefined = is(self, crate::hir::tags::UNDEFINED);
        self.terminate(Terminator::Branch {
            cond: undefined,
            then_target: absent,
            then_args: Vec::new(),
            else_target: present,
            else_args: Vec::new(),
        });
        self.switch_to(absent);
        let nfc = self.push(OpKind::ConstString(FORMS[0].0.into()), text, origin.clone());
        self.terminate(Terminator::Jump {
            target: merge,
            args: vec![nfc],
        });

        self.switch_to(present);
        let throwing = self.new_block();
        let converts = self.new_block();
        let symbol = is(self, crate::hir::tags::SYMBOL);
        self.terminate(Terminator::Branch {
            cond: symbol,
            then_target: throwing,
            then_args: Vec::new(),
            else_target: converts,
            else_args: Vec::new(),
        });
        self.switch_to(throwing);
        self.throw_provided_error(node, "TypeError", SYMBOL_FORM)?;
        if !self.is_terminated() {
            self.terminate(Terminator::Unreachable);
        }

        self.switch_to(converts);
        let converted = self.printer_text(node, form)?;
        if !self.is_terminated() {
            self.terminate(Terminator::Jump {
                target: merge,
                args: vec![converted],
            });
        }
        self.switch_to(merge);
        Ok(name)
    }

    /// `normalize` with a form named at run time: the runtime numbers the
    /// name, an unknown one throws here, and the number picks the form.
    fn normalize_by_name(
        &mut self,
        id: NodeId,
        receiver: ValueId,
        name: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(id);
        let form = self.push(
            OpKind::Call {
                callee: Callee::External("nts_str_normalization_form".to_owned()),
                args: vec![name],
                frame: None,
            },
            HirType::NUMBER,
            origin.clone(),
        );
        let zero = self.push(OpKind::ConstFloat(0.0), HirType::NUMBER, origin.clone());
        let unknown = self.push(
            OpKind::Binary {
                op: BinOp::Lt,
                lhs: form,
                rhs: zero,
            },
            HirType::Bool,
            origin.clone(),
        );
        let throwing = self.new_block();
        let carry_on = self.new_block();
        self.terminate(Terminator::Branch {
            cond: unknown,
            then_target: throwing,
            then_args: Vec::new(),
            else_target: carry_on,
            else_args: Vec::new(),
        });
        self.switch_to(throwing);
        self.throw_provided_error(id, "RangeError", UNKNOWN_FORM)?;
        if !self.is_terminated() {
            self.terminate(Terminator::Jump {
                target: carry_on,
                args: Vec::new(),
            });
        }
        self.switch_to(carry_on);
        Ok(self.push(
            OpKind::Call {
                callee: Callee::External("nts_str_normalize".to_owned()),
                args: vec![receiver, form],
                frame: None,
            },
            HirType::Managed(ManagedType::String),
            origin,
        ))
    }
}
