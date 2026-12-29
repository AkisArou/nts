//! `String.prototype.toLocaleLowerCase` and `toLocaleUpperCase`.
//!
//! Only four languages change case by rules of their own (`runtime/c`'s
//! `nts_unicode.c`): Azerbaijani and Turkish, Lithuanian, and Greek. A locale
//! written as a constant decides here which rules apply, and one whose language
//! has none calls the helper `toLowerCase` or `toUpperCase` calls, so its
//! program carries no locale table. Any other locale is read at run time by a
//! call that answers its rules, or that its tag is malformed: the runtime never
//! raises, so the `RangeError` is thrown by the lowering.

use super::{
    BinOp, Callee, Diagnostic, FuncBuilder, HirType, ManagedType, MethodsOf, NodeId, OpKind,
    Origin, Terminator, ValueId,
};

/// One direction's helpers: the default mapping, and the one a language's rules
/// change.
#[derive(Clone, Copy)]
pub(super) struct LocaleCase {
    method: &'static str,
    default: &'static str,
    tailored: &'static str,
}

/// The runtime's `NTS_CASING_ROOT`: no rules of its own.
const ROOT: u8 = 0;

/// The runtime's `NTS_CASING_*`, by language, for the codes a program writes.
const LANGUAGES: [(&str, u8); 4] = [("az", 1), ("tr", 1), ("lt", 2), ("el", 3)];

impl LocaleCase {
    /// The method's direction, where `name` is one of the two.
    pub(super) fn named(name: &str) -> Option<Self> {
        match name {
            "toLocaleLowerCase" => Some(Self {
                method: "toLocaleLowerCase",
                default: "nts_str_to_lower_case",
                tailored: "nts_str_to_locale_lower_case",
            }),
            "toLocaleUpperCase" => Some(Self {
                method: "toLocaleUpperCase",
                default: "nts_str_to_upper_case",
                tailored: "nts_str_to_locale_upper_case",
            }),
            _ => None,
        }
    }
}

/// The casing of a constant tag that is a two-letter language and at most a
/// two-letter region, the forms programs write. Any other tag is left to the
/// run-time reader, which knows the whole grammar.
fn constant_casing(tag: &str) -> Option<u8> {
    let (language, region) = tag.split_once('-').unwrap_or((tag, "US"));
    let two_letters =
        |part: &str| part.len() == 2 && part.bytes().all(|byte| byte.is_ascii_alphabetic());
    if !two_letters(language) || !two_letters(region) {
        return None;
    }
    Some(
        LANGUAGES
            .iter()
            .find(|(code, _)| language.eq_ignore_ascii_case(code))
            .map_or(ROOT, |&(_, casing)| casing),
    )
}

impl FuncBuilder<'_> {
    /// `s.toLocaleLowerCase(locales)` and `s.toLocaleUpperCase(locales)`.
    ///
    /// ECMA-402 reads the host's default locale for an absent argument and for
    /// an empty list. V8 does so only for the list, and answers an absent or
    /// `undefined` argument with the default mapping, whatever the host; that
    /// is what is done here.
    pub(super) fn lower_string_locale_case(
        &mut self,
        id: NodeId,
        receiver: ValueId,
        case: LocaleCase,
        arguments: &[NodeId],
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(id);
        let written = match arguments {
            [only] if self.is_the_undefined_literal(*only) => None,
            _ => arguments.first(),
        };
        let Some(&argument) = written else {
            return Ok(self.locale_case_call(case.default, vec![receiver], origin));
        };
        // Later arguments are evaluated and ignored, as a call's are.
        let mut args = vec![receiver];
        self.lower_method_arguments(id, (MethodsOf::String, case.method), arguments, &mut args)?;
        let locales = args[1];
        let constant = match &self.values[locales.0 as usize].kind {
            OpKind::ConstUndefined => Some(ROOT),
            OpKind::ConstString(tag) => tag.as_utf8().and_then(constant_casing),
            _ => None,
        };
        let casing = match constant {
            Some(ROOT) => {
                return Ok(self.locale_case_call(case.default, vec![receiver], origin));
            }
            Some(casing) => self.push(
                OpKind::ConstFloat(f64::from(casing)),
                HirType::NUMBER,
                origin.clone(),
            ),
            None => self.casing_of_locales(argument, locales)?,
        };
        Ok(self.locale_case_call(case.tailored, vec![receiver, casing], origin))
    }

    fn locale_case_call(&mut self, helper: &str, args: Vec<ValueId>, origin: Origin) -> ValueId {
        self.runtime_call(helper, args, HirType::Managed(ManagedType::String), origin)
    }

    /// The casing a locale argument asks for, by its representation: a tag, a
    /// tag that may be `undefined`, or a list of tags.
    fn casing_of_locales(&mut self, node: NodeId, locales: ValueId) -> Result<ValueId, Diagnostic> {
        let text = HirType::Managed(ManagedType::String);
        let absent = self.absences_of(node).unwrap_or_default();
        let ty = self.values[locales.0 as usize].ty.clone();
        match ty {
            HirType::Managed(ManagedType::Array(element))
                if *element == text && absent.is_empty() =>
            {
                self.casing_of_list(node, locales)
            }
            ty if ty == text && absent.is_empty() => self.casing_of_tag(node, locales),
            ty if ty == text && absent == [crate::hir::tags::UNDEFINED] => {
                let Some(condition) = self.absence_of(node, locales) else {
                    return self.casing_of_tag(node, locales);
                };
                self.casing_unless(
                    node,
                    condition,
                    |this, origin| {
                        this.push(OpKind::ConstFloat(f64::from(ROOT)), HirType::NUMBER, origin)
                    },
                    |this| this.casing_of_tag(node, locales),
                )
            }
            _ => Err(self.unsupported(
                node,
                "a locale argument other than a string, `undefined` or an array of strings",
            )),
        }
    }

    /// The first tag's casing, as V8 reads only the first; an empty list is
    /// the host's own locale.
    fn casing_of_list(&mut self, node: NodeId, list: ValueId) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(node);
        let length = self.push(OpKind::Length(list), HirType::NUMBER, origin.clone());
        let zero = self.push(OpKind::ConstFloat(0.0), HirType::NUMBER, origin.clone());
        let empty = self.push(
            OpKind::Binary {
                op: BinOp::Eq,
                lhs: length,
                rhs: zero,
            },
            HirType::Bool,
            origin.clone(),
        );
        self.casing_unless(
            node,
            empty,
            |this, origin| {
                this.runtime_call("nts_casing_of_host", Vec::new(), HirType::NUMBER, origin)
            },
            |this| {
                let first = this.push(
                    OpKind::ArrayGet {
                        array: list,
                        index: zero,
                        checked: true,
                    },
                    HirType::Managed(ManagedType::String),
                    origin,
                );
                this.casing_of_tag(node, first)
            },
        )
    }

    /// `special` where `condition` holds, and otherwise `casing`.
    fn casing_unless(
        &mut self,
        node: NodeId,
        condition: ValueId,
        special: impl FnOnce(&mut Self, Origin) -> ValueId,
        casing: impl FnOnce(&mut Self) -> Result<ValueId, Diagnostic>,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(node);
        let merge = self.new_block();
        let merged = self.push_block_param(merge, HirType::NUMBER, origin.clone());
        let when = self.new_block();
        let otherwise = self.new_block();
        self.terminate(Terminator::Branch {
            cond: condition,
            then_target: when,
            then_args: Vec::new(),
            else_target: otherwise,
            else_args: Vec::new(),
        });
        self.switch_to(when);
        let value = special(self, origin);
        self.terminate(Terminator::Jump {
            target: merge,
            args: vec![value],
        });
        self.switch_to(otherwise);
        let value = casing(self)?;
        if !self.is_terminated() {
            self.terminate(Terminator::Jump {
                target: merge,
                args: vec![value],
            });
        }
        self.switch_to(merge);
        Ok(merged)
    }

    /// The casing of a tag known at run time, throwing node's `RangeError` for
    /// a malformed one.
    fn casing_of_tag(&mut self, node: NodeId, tag: ValueId) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(node);
        let casing = self.push(
            OpKind::Call {
                callee: Callee::External("nts_casing_of_locale".to_owned()),
                args: vec![tag],
                frame: None,
            },
            HirType::NUMBER,
            origin.clone(),
        );
        let zero = self.push(OpKind::ConstFloat(0.0), HirType::NUMBER, origin.clone());
        let malformed = self.push(
            OpKind::Binary {
                op: BinOp::Lt,
                lhs: casing,
                rhs: zero,
            },
            HirType::Bool,
            origin.clone(),
        );
        let throwing = self.new_block();
        let carry_on = self.new_block();
        self.terminate(Terminator::Branch {
            cond: malformed,
            then_target: throwing,
            then_args: Vec::new(),
            else_target: carry_on,
            else_args: Vec::new(),
        });
        self.switch_to(throwing);
        let prefix = self.push(
            OpKind::ConstString("Invalid language tag: ".into()),
            HirType::Managed(ManagedType::String),
            origin,
        );
        let message = self.checked_concat(node, prefix, tag)?;
        self.throw_provided_error_text(node, "RangeError", message)?;
        if !self.is_terminated() {
            self.terminate(Terminator::Jump {
                target: carry_on,
                args: Vec::new(),
            });
        }
        self.switch_to(carry_on);
        Ok(casing)
    }
}

#[cfg(test)]
mod tests {
    use super::constant_casing;

    #[test]
    fn a_constant_tag_is_decided_only_where_its_form_is_simple() {
        assert_eq!(constant_casing("tr"), Some(1));
        assert_eq!(constant_casing("AZ-az"), Some(1));
        assert_eq!(constant_casing("lt-LT"), Some(2));
        assert_eq!(constant_casing("el"), Some(3));
        assert_eq!(constant_casing("en-US"), Some(0));
        for left_to_run_time in [
            "",
            "t",
            "tur",
            "tr_TR",
            "tr-",
            "tr-Latn",
            "tr-TR-u-co-search",
        ] {
            assert_eq!(constant_casing(left_to_run_time), None);
        }
    }
}
