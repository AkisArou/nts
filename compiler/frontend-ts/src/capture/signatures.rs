//! Owned call contracts and the declaration selected by overload resolution.

use nts_frontend_tsrs::{self as native, Signature};
use nts_semantic_schema::{
    AmbientAccess, AmbientMember, AmbientMemberKind, CallTarget, ConstantValue, NodeId, NodeKind,
    ParameterRecord, SignatureId, SignatureRecord, SnapshotError, SymbolId, TypePredicate, syntax,
};

use super::{Capture, arena_index, symbols::semantic_name};

impl<'p> Capture<'p, '_> {
    pub(super) fn intern_signature(
        &mut self,
        signature: Signature<'p>,
        construct: bool,
    ) -> Result<SignatureId, SnapshotError> {
        if let Some(id) = self.signatures.get(&(signature, construct)) {
            return Ok(*id);
        }
        let mut parameters = Vec::new();
        for parameter in signature.parameters() {
            parameters.push(ParameterRecord {
                name: semantic_name(parameter.name)?,
                ty: self.intern_type(parameter.ty)?,
                optional: parameter.optional || parameter.has_initializer,
                rest: parameter.rest,
            });
        }
        let mut type_parameters = Vec::new();
        for parameter in signature.type_parameters() {
            type_parameters.push(self.intern_type(parameter)?);
        }
        let return_type = self.intern_type(signature.return_type())?;
        let this_type = match signature.this_parameter() {
            Some(parameter) => Some(self.intern_type(parameter.ty)?),
            None => None,
        };
        let type_predicate = match signature.predicate() {
            Some(predicate) => Some(TypePredicate {
                narrowed_to: match predicate.narrowed_type {
                    Some(ty) => Some(self.intern_type(ty)?),
                    None => None,
                },
                asserts: predicate.asserts,
            }),
            None => None,
        };
        let id = SignatureId(arena_index(self.snapshot.signatures.len())?);
        self.snapshot.signatures.push(SignatureRecord {
            parameters,
            return_type,
            type_parameters,
            is_construct: construct,
            type_predicate,
            this_type,
        });
        self.signatures.insert((signature, construct), id);
        Ok(id)
    }

    fn through_value_wrappers(&self, mut expression: NodeId) -> Option<NodeId> {
        while matches!(
            self.snapshot.nodes[expression.0 as usize].kind,
            NodeKind::Syntax(
                syntax::PARENTHESIZED_EXPRESSION
                    | syntax::AS_EXPRESSION
                    | syntax::TYPE_ASSERTION_EXPRESSION
                    | syntax::NON_NULL_EXPRESSION
                    | syntax::SATISFIES_EXPRESSION
            )
        ) {
            let outer = &self.snapshot.nodes[expression.0 as usize];
            expression = *if outer.kind == NodeKind::Syntax(syntax::TYPE_ASSERTION_EXPRESSION) {
                outer.children.last()?
            } else {
                outer.children.first()?
            };
        }
        Some(expression)
    }

    fn ambient_member_receiver(&self, access: NodeId) -> Option<NodeId> {
        let mut expression = access;
        while let NodeKind::Syntax(
            syntax::PROPERTY_ACCESS_EXPRESSION | syntax::ELEMENT_ACCESS_EXPRESSION,
        ) = self.snapshot.nodes[expression.0 as usize].kind
        {
            expression = self.through_value_wrappers(
                *self.snapshot.nodes[expression.0 as usize]
                    .children
                    .first()?,
            )?;
        }
        (expression != access && self.snapshot.ambient_values.contains_key(&expression))
            .then_some(expression)
    }

    /// The checked signature still describes arguments and results. Its
    /// declaration can name a different function (for example via `typeof`).
    /// Only a named runtime supplier can provide a direct call target here.
    fn ambient_direct_callee(
        &self,
        mut symbol: SymbolId,
        kind: NodeKind,
        original: Option<native::Node<'p>>,
    ) -> Option<native::Node<'p>> {
        for _ in 0..self.snapshot.symbols.len() {
            let record = &self.snapshot.symbols[symbol.0 as usize];
            if let Some(target) = record.aliased {
                symbol = target;
            } else {
                let has_kind = |id: &NodeId| self.snapshot.nodes[id.0 as usize].kind == kind;
                if original
                    .and_then(|node| self.nodes.get(&node))
                    .is_some_and(|node| has_kind(node) && record.declarations.contains(node))
                {
                    return original;
                }
                return record
                    .declarations
                    .iter()
                    .copied()
                    .find(has_kind)
                    .and_then(|id| self.native_nodes[id.0 as usize]);
            }
        }
        None
    }

    fn runtime_callee(
        &mut self,
        call: NodeId,
        original: Option<native::Node<'p>>,
        construct: bool,
    ) -> Option<native::Node<'p>> {
        if self.snapshot.ambient_values.is_empty() {
            return original;
        }
        let Some(callee) = self.snapshot.nodes[call.0 as usize]
            .children
            .first()
            .and_then(|&node| self.through_value_wrappers(node))
        else {
            return original;
        };
        let function = NodeKind::Syntax(syntax::FUNCTION_DECLARATION);
        if let Some(member) = self.snapshot.ambient_members.get(&callee) {
            let kind = match member.kind {
                AmbientMemberKind::Static => NodeKind::Syntax(syntax::METHOD_DECLARATION),
                AmbientMemberKind::Namespace => function,
            };
            return member
                .target
                .filter(|_| !construct)
                .and_then(|member| self.ambient_direct_callee(member, kind, original));
        }
        if !construct && let Some(value) = self.snapshot.ambient_values.get(&callee) {
            return match value.access {
                AmbientAccess::Read(supplier) => {
                    self.ambient_direct_callee(supplier, function, original)
                }
                _ => None,
            };
        }
        // A computed key can resolve a checked signature without identifying
        // the member of the runtime receiver. Keep ordinary instance dispatch.
        if self.ambient_member_receiver(callee).is_some()
            && let Some(declaration) = original
        {
            if declaration.attributes().modifiers.static_ {
                self.snapshot.ambient_members.insert(
                    callee,
                    AmbientMember {
                        kind: AmbientMemberKind::Static,
                        target: None,
                    },
                );
                return None;
            }
            if declaration.is_function_declaration() {
                return None;
            }
        }
        original
    }

    pub(super) fn capture_calls_and_constants(&mut self) -> Result<(), SnapshotError> {
        for index in 0..self.native_nodes.len() {
            let Some(node) = self.native_nodes[index] else {
                continue;
            };
            let id = NodeId(arena_index(index)?);
            let kind = self.snapshot.nodes[index].kind;
            // Only where it differs from what the declaration's type already
            // says, which is every declaration of an overload set but the first:
            // see `SemanticSnapshot::declared_signatures`.
            if self.queries[index].types
                && let Some(declared) = node.declared_signature()
                && node
                    .ty()
                    .signatures(native::SignatureKind::Call)
                    .first()
                    .is_some_and(|first| *first != declared)
            {
                let signature = self.intern_signature(declared, false)?;
                self.snapshot.declared_signatures.insert(id, signature);
            }
            if matches!(
                kind,
                NodeKind::Syntax(
                    syntax::CALL_EXPRESSION
                        | syntax::NEW_EXPRESSION
                        | syntax::TAGGED_TEMPLATE_EXPRESSION
                )
            ) && let Some(signature) = node.resolved_signature()
            {
                let construct = kind == NodeKind::Syntax(syntax::NEW_EXPRESSION);
                let target = self.runtime_callee(id, signature.declaration(), construct);
                let callee = target.and_then(|node| self.nodes.get(&node).copied());
                let declaration = target
                    .map(|node| self.declaration_site(node))
                    .transpose()?
                    .flatten();
                let signature = self.intern_signature(signature, construct)?;
                self.snapshot.call_targets.insert(
                    id,
                    CallTarget {
                        signature,
                        callee,
                        declaration,
                    },
                );
            }
            if matches!(
                kind,
                NodeKind::Syntax(syntax::ENUM_MEMBER | syntax::PROPERTY_ACCESS_EXPRESSION)
            ) {
                let constant = match node.constant() {
                    Some(native::Constant::Number(number)) => Some(ConstantValue::Number(number)),
                    Some(native::Constant::String(text)) => {
                        Some(ConstantValue::String(match text.utf8() {
                            Some(text) => text.into(),
                            None => nts_semantic_schema::JsText::from_utf16(text.utf16().to_vec()),
                        }))
                    }
                    None => None,
                };
                if let Some(constant) = constant {
                    self.snapshot.constants.insert(id, constant);
                }
            }
        }
        Ok(())
    }
}
