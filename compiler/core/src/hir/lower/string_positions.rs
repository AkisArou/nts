//! String searches and relative indexing share the source argument boundary.
//!
//! Evaluate every argument before converting the position. The numeric builtin
//! catalog owns explicit `undefined`; omission selects the original helper.
//! Runtime helpers then apply `ToIntegerOrInfinity` and UTF-16 length clamping.

use super::{
    Diagnostic, FuncBuilder, HirType, ManagedType, MethodsOf, NodeId, NumericBuiltin, ValueId,
};

impl FuncBuilder<'_> {
    pub(super) fn lower_positioned_string_method(
        &mut self,
        id: NodeId,
        receiver: ValueId,
        name: &str,
        arguments: &[NodeId],
    ) -> Result<Option<ValueId>, Diagnostic> {
        let (plain, positioned, ty) = match name {
            "indexOf" => ("nts_str_index_of", "nts_str_index_of_from", HirType::NUMBER),
            "lastIndexOf" => (
                "nts_str_last_index_of",
                "nts_str_last_index_of_from",
                HirType::NUMBER,
            ),
            "includes" => ("nts_str_includes", "nts_str_includes_from", HirType::Bool),
            "startsWith" => (
                "nts_str_starts_with",
                "nts_str_starts_with_at",
                HirType::Bool,
            ),
            "endsWith" => ("nts_str_ends_with", "nts_str_ends_with_at", HirType::Bool),
            "at" => (
                "nts_str_relative_at",
                "nts_str_relative_at",
                HirType::Managed(ManagedType::String),
            ),
            _ => return Ok(None),
        };
        let mut sources = arguments.to_vec();
        if name != "at"
            && let Some(source) = sources.first_mut()
        {
            let raw = self.through_assertions(*source);
            // A cast between nullable and present strings never changes what
            // an implicit search converts.
            if raw != *source
                && self.type_of(raw) == Some(HirType::Managed(ManagedType::String))
                && self.type_of(*source) == Some(HirType::Managed(ManagedType::String))
                && self
                    .absences_of(raw)
                    .is_some_and(|absent| !absent.is_empty())
                && !super::assertions::checks_erased_primitive(
                    self,
                    self.through_parentheses(*source),
                    &HirType::Managed(ManagedType::String),
                )
            {
                *source = raw;
            }
        }
        let values = self.builtin_raw_arguments(
            NumericBuiltin::Method(MethodsOf::String, name),
            &sources,
            Some(if name == "at" { 1 } else { 2 }),
        )?;
        let mut args = vec![receiver];
        let position = if name == "at" {
            0
        } else {
            let Some(needle) = values.first() else {
                return Err(
                    self.unsupported(id, "a search with no argument, which looks for `undefined`")
                );
            };
            let source = sources[0];
            let needle = if let Some(string) = self.proven_string(source, *needle) {
                string
            } else {
                let needle = self.claim_as_erased(source, *needle);
                if matches!(name, "includes" | "startsWith" | "endsWith")
                    && self.may_be_object(source, needle)
                {
                    self.reject_regexp_needle(id, source, needle, name)?;
                }
                self.as_implicit_string_at(id, source, needle)?
            };
            args.push(needle);
            1
        };
        let helper = if let Some(value) = values.get(position) {
            let value = self.builtin_number_argument(
                (id, arguments[position]),
                NumericBuiltin::Method(MethodsOf::String, name),
                position + 1,
                *value,
            )?;
            args.push(value);
            positioned
        } else if name == "at" {
            args.push(self.push(
                super::OpKind::ConstFloat(0.0),
                HirType::NUMBER,
                self.origin(id),
            ));
            plain
        } else {
            plain
        };
        Ok(Some(self.runtime_call(helper, args, ty, self.origin(id))))
    }

    fn reject_regexp_needle(
        &mut self,
        at: NodeId,
        source: NodeId,
        value: ValueId,
        name: &str,
    ) -> Result<(), Diagnostic> {
        let origin = self.origin(source);
        let value = self.coerce_from(value, &HirType::Erased, at, source)?;
        let regexp = self.call_runtime("nts_is_regexp", vec![value], HirType::Bool, &origin);
        let throw = self.new_block();
        let plain = self.new_block();
        self.branch_empty(regexp, throw, plain);
        self.switch_to(throw);
        self.lower_arm(|this| {
            this.throw_provided_error(
                at,
                "TypeError",
                &format!(
                    "First argument to String.prototype.{name} must not be a regular expression"
                ),
            )
        })?;
        if !self.is_terminated() {
            self.terminate(super::Terminator::Unreachable);
        }
        self.switch_to(plain);
        Ok(())
    }

    /// `value`, the lowered `argument`, as a string the runtime may read: one
    /// whose representation is a string and whose source cannot be absent.
    ///
    /// A string helper reads its string parameters through `const NtsString *`
    /// and has no answer for a null one, so anything less is `None` and the
    /// caller refuses by name. Recovery establishes only representation: the
    /// source's absences are read independently of the erasure flag, under
    /// any assertion unless that assertion is an erased-to-string check. The
    /// explicit `String(value)` printer also accepts Symbol, so it cannot
    /// stand in for a builtin's implicit `ToString`.
    pub(super) fn proven_string(&self, argument: NodeId, value: ValueId) -> Option<ValueId> {
        let value = self.string_payload(value)?;
        let string = HirType::Managed(ManagedType::String);
        let source = self.through_parentheses(argument);
        let source = if super::assertions::checks_erased_primitive(self, source, &string) {
            source
        } else {
            self.through_assertions(source)
        };
        self.absences_of(source)
            .is_some_and(|absent| absent.is_empty())
            .then_some(value)
    }

    /// `value` where its representation is a string. Widening to any does not
    /// change an existing string payload, so an `Erase` of a string is looked
    /// through.
    pub(super) fn string_payload(&self, value: ValueId) -> Option<ValueId> {
        let string = HirType::Managed(ManagedType::String);
        let value = match self.values[value.0 as usize].kind {
            super::OpKind::Erase {
                value,
                absent: super::Absent::Impossible,
                ..
            } if self.values[value.0 as usize].ty == string => value,
            _ => value,
        };
        let op = &self.values[value.0 as usize];
        (op.ty == string && !crate::hir::claims::is_claim(&op.kind)).then_some(value)
    }
}
