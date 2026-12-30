//! Construct and call methods on the supplied Date representation.

use super::primitive_conversion::{NumberHint, PrimitiveHint};
use super::{Diagnostic, FuncBuilder, HirType, ManagedType, NodeId, OpKind, Terminator, ValueId};

const DATE: HirType = HirType::Managed(ManagedType::Date);

impl FuncBuilder<'_> {
    /// `new Date(value)` with the numeric Date provider. `new Date(date)`
    /// copies the internal slot before ordinary conversion.
    ///
    /// One argument and one allocation. The normalisation the specification
    /// calls `TimeClip` -- truncate toward zero, NaN outside +/-8.64e15 -- is
    /// the runtime's, done once at construction rather than at every read,
    /// because it is observable: `new Date(1.5).getTime()` is 1.
    ///
    /// **`new Date()` with no argument is refused**, and so is `Date.now()`.
    /// Both read a wall clock this runtime has no capability for, and neither
    /// could be checked if it did: the differential compares against node, and
    /// node would answer with its instant and this with a later one. That is
    /// the same reason `Math.random` is absent -- "the one member of the family
    /// no differential can check".
    pub(super) fn lower_new_date(&mut self, id: NodeId) -> Result<ValueId, Diagnostic> {
        let arguments = self.arguments_of(id);
        let [only] = arguments.as_slice() else {
            return Err(self.unsupported(
                id,
                "a `new Date` with no argument, which reads a clock this compiler has no \
                 capability for and no differential could check",
            ));
        };
        let value = self.lower_expecting(*only, &HirType::Erased)?;
        let ms = self.date_argument(id, *only, value)?;
        let ms = self.coerce(ms, &HirType::NUMBER, id)?;
        let origin = self.origin(id);
        Ok(self.call_runtime(
            "nts_date_new",
            vec![ms],
            HirType::Managed(ManagedType::Date),
            &origin,
        ))
    }

    fn date_argument(
        &mut self,
        site: NodeId,
        source: NodeId,
        value: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(site);
        let ty = &self.values[value.0 as usize].ty;
        let date_source = (*ty == DATE).then_some(source).or_else(|| {
            (*ty == HirType::Erased)
                .then(|| self.date_representation_source(source))
                .flatten()
        });
        if date_source.is_some_and(|date| {
            self.absences_of(date)
                .is_some_and(|absent| absent.is_empty())
        }) {
            let date = if *ty == DATE {
                value
            } else {
                self.push(OpKind::unerase(value), DATE, origin.clone())
            };
            return Ok(self.call_runtime("nts_date_value", vec![date], HirType::NUMBER, &origin));
        }
        let nullable = self
            .absences_of(source)
            .is_some_and(|absent| !absent.is_empty());
        if *ty != HirType::Erased && *ty != DATE && !nullable {
            let primitive =
                self.convert_to_primitive(site, source, value, PrimitiveHint::Default)?;
            return self.date_from_primitive(site, primitive);
        }
        let value = self.coerce(value, &HirType::Erased, source)?;
        let copied = self.call_runtime("nts_is_date", vec![value], HirType::Bool, &origin);
        let date = self.new_block();
        let other = self.new_block();
        let done = self.new_block();
        let result = self.push_block_param(done, HirType::NUMBER, origin.clone());
        self.branch_empty(copied, date, other);
        self.switch_to(date);
        let raw_date = self.push(OpKind::unerase(value), DATE, origin.clone());
        let ms = self.call_runtime("nts_date_value", vec![raw_date], HirType::NUMBER, &origin);
        self.terminate(Terminator::Jump {
            target: done,
            args: vec![ms],
        });
        self.switch_to(other);
        // The rejected arm of the Date test can only hold an absence when
        // the source is statically Date or an absence.
        let primitive = if date_source.is_some() {
            value
        } else {
            self.convert_to_primitive(site, source, value, PrimitiveHint::Default)?
        };
        let ms = self.date_from_primitive(site, primitive)?;
        let ms = self.coerce(ms, &HirType::NUMBER, site)?;
        self.terminate(Terminator::Jump {
            target: done,
            args: vec![ms],
        });
        self.switch_to(done);
        Ok(result)
    }

    fn date_from_primitive(&mut self, site: NodeId, value: ValueId) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(site);
        let reason = "a Date constructed from text, whose parsing is supplied by the Date provider (see #1862)";
        match self.values[value.0 as usize].ty {
            HirType::Managed(ManagedType::String) => return Err(self.unsupported(site, reason)),
            HirType::Erased => {
                let tag = self.primitive_tag(site, value);
                let is_text =
                    self.compare_tag(tag, super::BinOp::Eq, crate::hir::tags::STRING, &origin);
                self.stop_when(site, is_text, reason);
            }
            _ => {}
        }
        self.number_from_primitive(site, value, NumberHint::Number, false)
    }

    pub(super) fn lower_date_method(
        &mut self,
        id: NodeId,
        receiver: ValueId,
        member: NodeId,
        arguments: &[NodeId],
    ) -> Result<ValueId, Diagnostic> {
        let name = self
            .literal_name(member)
            .ok_or_else(|| self.unsupported(id, "a `Date` member the program computes"))?;
        if !arguments.is_empty() {
            return Err(self.unsupported(id, &format!("a `Date.{name}` with arguments")));
        }
        let origin = self.origin(id);
        match name.as_str() {
            "getTime" | "valueOf" => {
                Ok(self.call_runtime("nts_date_value", vec![receiver], HirType::NUMBER, &origin))
            }
            "toISOString" => Err(self.unsupported(
                id,
                "`Date.toISOString`, which needs a selected source provider",
            )),
            // Named individually so the message says which family it is in.
            "getFullYear" | "getMonth" | "getDate" | "getHours" | "getMinutes" | "getSeconds"
            | "getMilliseconds" | "getDay" | "getTimezoneOffset" => Err(self.unsupported(
                id,
                &format!(
                    "`Date.{name}`, which reads a *local* calendar -- that needs a timezone \
                         database this compiler does not carry, and would make one program \
                         answer differently on two machines"
                ),
            )),
            _ => Err(self.unsupported(id, &format!("`Date.{name}`"))),
        }
    }
}
