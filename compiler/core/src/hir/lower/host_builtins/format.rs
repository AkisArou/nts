//! Specialize a written format string to the operands it consumes. Evaluation
//! of the original operands always precedes any conversion or inspection.

use super::super::{
    Diagnostic, FuncBuilder, HirType, ManagedType, NodeId, OpKind, ValueId, syntax,
};
use nts_semantic_schema::{JsText, LiteralValue, TypeKind};

#[derive(Clone, Copy)]
enum Directive {
    String,
    Number,
    Integer,
    Float,
    Json,
    Hidden,
    Object,
    Style,
}

impl Directive {
    fn from_unit(unit: u16) -> Option<Self> {
        Some(match u8::try_from(unit).ok()? {
            b's' => Self::String,
            b'd' => Self::Number,
            b'i' => Self::Integer,
            b'f' => Self::Float,
            b'j' => Self::Json,
            b'o' => Self::Hidden,
            b'O' => Self::Object,
            b'c' => Self::Style,
            _ => return None,
        })
    }
}

enum Part {
    Literal(JsText),
    Value(Directive),
}

struct Format {
    parts: Vec<Part>,
    consumed: usize,
}

impl Format {
    fn written(format: &JsText, available: usize) -> Option<Self> {
        let units = format.utf16();
        let mut parts = Vec::new();
        let mut text = Vec::new();
        let mut consumed = 0;
        let mut at = 0;
        let mut changed = false;
        while at < units.len() {
            if units[at] == u16::from(b'%')
                && let Some(&next) = units.get(at + 1)
            {
                // Node skips both units of an unknown specifier too.
                at += 2;
                if next == u16::from(b'%') {
                    text.push(next);
                    changed = true;
                } else if consumed < available
                    && let Some(directive) = Directive::from_unit(next)
                {
                    if !text.is_empty() {
                        parts.push(Part::Literal(JsText::from_utf16(std::mem::take(&mut text))));
                    }
                    parts.push(Part::Value(directive));
                    consumed += 1;
                    changed = true;
                } else {
                    text.extend([u16::from(b'%'), next]);
                }
            } else {
                text.push(units[at]);
                at += 1;
            }
        }
        if !text.is_empty() {
            parts.push(Part::Literal(JsText::from_utf16(text)));
        }
        changed.then_some(Self { parts, consumed })
    }
}

impl FuncBuilder<'_> {
    pub(super) fn lower_console_format(
        &mut self,
        site: NodeId,
        arguments: &[NodeId],
    ) -> Result<Option<ValueId>, Diagnostic> {
        let [first, operands @ ..] = arguments else {
            return Ok(None);
        };
        if operands.is_empty() {
            return Ok(None);
        }
        let Some(written) = self.written_console_format(*first) else {
            return Ok(None);
        };
        let plan = Format::written(&written, operands.len());
        // A written percent with no reachable directive still prints
        // verbatim. Exclude it from the unknown-format refusal below.
        let Some(plan) = plan else {
            if written.encode_utf16().any(|unit| unit == u16::from(b'%')) {
                return self
                    .render_console_format(
                        site,
                        operands,
                        Format {
                            parts: vec![Part::Literal(written)],
                            consumed: 0,
                        },
                    )
                    .map(Some);
            }
            return Ok(None);
        };
        self.render_console_format(site, operands, plan).map(Some)
    }

    fn written_console_format(&self, site: NodeId) -> Option<JsText> {
        let node = nts_semantic_schema::walk::through_value_wrappers(self.snapshot, site)?;
        match self.kind_of(node)? {
            syntax::STRING_LITERAL => {
                let ty = self.snapshot.node_types.get(&node)?;
                let TypeKind::Literal(LiteralValue::String(text)) =
                    &self.snapshot.types[ty.0 as usize].kind
                else {
                    return None;
                };
                Some(text.clone())
            }
            syntax::NO_SUBSTITUTION_TEMPLATE_LITERAL => self.node(node).text.clone(),
            _ => None,
        }
    }

    fn render_console_format(
        &mut self,
        site: NodeId,
        operands: &[NodeId],
        plan: Format,
    ) -> Result<ValueId, Diagnostic> {
        let text = HirType::Managed(ManagedType::String);
        let values = operands
            .iter()
            .map(|&argument| self.console_operand(argument, true))
            .collect::<Result<Vec<_>, _>>()?;
        let mut line = None;
        let mut arguments = operands.iter().copied().zip(values);
        for part in plan.parts {
            let word = match part {
                Part::Literal(word) => {
                    self.push(OpKind::ConstString(word), text.clone(), self.origin(site))
                }
                Part::Value(directive) => {
                    let Some((argument, operand)) = arguments.next() else {
                        unreachable!("the format plan only consumes available arguments");
                    };
                    self.console_directive(argument, operand, directive)?
                }
            };
            line = Some(self.checked_join(site, line, word)?);
        }
        debug_assert_eq!(operands.len() - arguments.len(), plan.consumed);
        for (argument, (value, spelled)) in arguments {
            let space = self.push(
                OpKind::ConstString(" ".into()),
                text.clone(),
                self.origin(site),
            );
            line = Some(self.checked_join(site, line, space)?);
            let word = if spelled {
                value
            } else {
                self.console_top(argument, value, true)?
            };
            line = Some(self.checked_join(site, line, word)?);
        }
        Ok(line
            .unwrap_or_else(|| self.push(OpKind::ConstString("".into()), text, self.origin(site))))
    }

    fn console_directive(
        &mut self,
        argument: NodeId,
        (value, spelled): (ValueId, bool),
        directive: Directive,
    ) -> Result<ValueId, Diagnostic> {
        let text = HirType::Managed(ManagedType::String);
        match directive {
            Directive::Style => {
                Ok(self.push(OpKind::ConstString("".into()), text, self.origin(argument)))
            }
            Directive::Number | Directive::Integer | Directive::Float => {
                self.console_numeric_directive(argument, value, spelled, directive)
            }
            Directive::Json => self.json_console_argument(argument, value, spelled),
            Directive::String if spelled => Ok(value),
            Directive::Object | Directive::Hidden if spelled => Ok(value),
            Directive::String | Directive::Object | Directive::Hidden => {
                let depth = match directive {
                    Directive::String => Some(0),
                    Directive::Hidden => Some(4),
                    _ => None,
                };
                if let Some(inspected) = self.inspect_aggregate_at_depth(argument, value, depth) {
                    return inspected;
                }
                if !matches!(directive, Directive::String)
                    && self.values[value.0 as usize].ty == text
                    && !self.only_absences(argument)
                    && self.absences_of(argument).is_none()
                {
                    return self.inspect_quoted_argument(argument, value);
                }
                self.inspected(argument, value)
            }
        }
    }

    fn console_numeric_directive(
        &mut self,
        argument: NodeId,
        value: ValueId,
        spelled: bool,
        directive: Directive,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(argument);
        let ty = self.values[value.0 as usize].ty.clone();
        let number = if ty == HirType::Managed(ManagedType::Symbol) {
            self.push(OpKind::ConstFloat(f64::NAN), HirType::NUMBER, origin)
        } else if ty == HirType::BigInt && !matches!(directive, Directive::Float) {
            return self.inspected(argument, value);
        } else if matches!(directive, Directive::Number) {
            if spelled {
                let null = matches!(&self.values[value.0 as usize].kind, OpKind::ConstString(word) if word.as_utf8() == Some("null"));
                self.push(
                    OpKind::ConstFloat(if null { 0.0 } else { f64::NAN }),
                    HirType::NUMBER,
                    origin,
                )
            } else {
                self.coerce_explicit_number(argument, argument, value)?
            }
        } else {
            let value = if spelled {
                value
            } else {
                self.as_implicit_string_at(argument, argument, value)?
            };
            if matches!(directive, Directive::Integer) {
                let radix = self.push(OpKind::ConstFloat(0.0), HirType::NUMBER, origin.clone());
                self.runtime_call("nts_parse_int", vec![value, radix], HirType::NUMBER, origin)
            } else {
                self.runtime_call("nts_parse_float", vec![value], HirType::NUMBER, origin)
            }
        };
        self.inspected(argument, number)
    }
}
