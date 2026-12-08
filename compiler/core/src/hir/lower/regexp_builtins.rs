//! Lower the checked `RegExp` representation and literal builtins.

use super::{
    Diagnostic, FuncBuilder, HirType, ManagedType, NodeId, OpKind, ValueId, class_symbol,
    declares_a_class, instance_type_of, representation_word, syntax,
};
use crate::hir::{native::Pointee, regexp};
use nts_semantic_schema::VariableKind;
use std::sync::Arc;

impl FuncBuilder<'_> {
    /// A source class asserted as `RegExpConstructor` still constructs its
    /// own instance. An inferred constant keeps the initializer's storage.
    pub(super) fn regexp_source_representation(&self, id: NodeId) -> Option<HirType> {
        let construction = match self.kind_of(id)? {
            syntax::NEW_EXPRESSION => id,
            syntax::IDENTIFIER => {
                let symbol = self.node(id).symbol?;
                let [declaration] = self.snapshot.symbols[symbol.0 as usize]
                    .declarations
                    .as_slice()
                else {
                    return None;
                };
                if self.kind_of(*declaration) != Some(syntax::VARIABLE_DECLARATION)
                    || self.declaration_kind(*declaration) != VariableKind::Const
                {
                    return None;
                }
                let [Some(name), _, None, Some(initializer)] =
                    self.child_slots::<4>(*declaration)?
                else {
                    return None;
                };
                if self.kind_of(name) != Some(syntax::IDENTIFIER) {
                    return None;
                }
                self.through_parentheses(initializer)
            }
            _ => return None,
        };
        let site = self
            .invocation(construction)
            .filter(|site| site.construct)?;
        let reference = self.referenced_value(site.callee)?;
        let declaration = self.referenced_declaration(reference.symbol)?;
        if !self.kind_of(declaration).is_some_and(declares_a_class) {
            return None;
        }
        let instance = instance_type_of(self.snapshot, declaration)?;
        if !self.an_implemented_class(class_symbol(self.snapshot, instance)?) {
            return None;
        }
        self.represent(instance)
            .filter(|ty| matches!(ty, HirType::Managed(ManagedType::Object(_))))
    }

    /// Why a managed value cannot be read as another across `RegExp` storage.
    ///
    /// Only a `RegExp` holds a matcher. Every other managed representation,
    /// including the instance of a class asserted as `RegExpConstructor`, is
    /// a different struct; the conversion is refused by name rather than made
    /// a pointer cast that the runtime would call through.
    pub(super) fn crossing_regexp_storage(&self, have: &HirType, want: &HirType) -> Option<String> {
        let regexp = HirType::Managed(ManagedType::RegExp);
        if (*have == regexp) == (*want == regexp) {
            return None;
        }
        let word = |ty: &HirType| match ty {
            HirType::Managed(ManagedType::Object(at)) => self.type_in_a_message(*at),
            _ => representation_word(ty).to_owned(),
        };
        Some(format!(
            "{} where {} is wanted -- a RegExp keeps its compiled matcher and `lastIndex` in \
             the runtime's own storage, so a pointer to one is not a pointer to the other",
            word(have),
            word(want)
        ))
    }

    pub(super) fn lower_regexp_literal(&mut self, id: NodeId) -> Result<ValueId, Diagnostic> {
        let token = self.node(id).text.as_ref().ok_or_else(|| {
            self.unsupported(id, "a regular expression literal without source text")
        })?;
        let matcher = regexp::literal(token).map_err(|error| match error {
            regexp::Error::Syntax(message) => Diagnostic::error(
                regexp::SYNTAX_DIAGNOSTIC,
                format!("SyntaxError: invalid regular expression: {message}"),
                self.location(id),
            ),
            regexp::Error::Unsupported(atom) => {
                self.unsupported(id, &format!("{atom} in a regular expression literal"))
            }
            regexp::Error::Flag(flag) => {
                self.unsupported(id, &format!("regular expression literal flag `{flag}`"))
            }
        })?;
        let origin = self.origin(id);
        let descriptor = self.push(
            OpKind::RegExpMatcher(Arc::new(matcher)),
            HirType::NativePointer(Pointee::Void),
            origin.clone(),
        );
        Ok(self.call_runtime(
            "nts_regexp_new",
            vec![descriptor],
            HirType::Managed(ManagedType::RegExp),
            &origin,
        ))
    }

    pub(super) fn lower_regexp_method(
        &mut self,
        id: NodeId,
        receiver: ValueId,
        member: NodeId,
        arguments: &[NodeId],
    ) -> Result<ValueId, Diagnostic> {
        let name = self
            .called_member_name(member)
            .ok_or_else(|| self.unsupported(id, "a computed RegExp method name"))?;
        if name != "test" {
            return Err(self.unsupported(id, &format!("`RegExp.prototype.{name}`")));
        }
        let [argument] = arguments else {
            return Err(
                self.unsupported(id, "`RegExp.prototype.test` without exactly one argument")
            );
        };
        let input = self.lower_expression(*argument)?;
        let input = self.proven_string(*argument, input).ok_or_else(|| {
            self.unsupported(*argument, "`RegExp.prototype.test` argument coercion")
        })?;
        let origin = self.origin(id);
        Ok(self.call_runtime(
            "nts_regexp_test",
            vec![receiver, input],
            HirType::Bool,
            &origin,
        ))
    }
}
