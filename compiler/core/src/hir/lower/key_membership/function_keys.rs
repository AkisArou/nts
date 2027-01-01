//! Callable objects have language-defined keys. Their layout holds captures,
//! and the authored declaration determines the keys without reading storage.

use nts_semantic_schema::{DeclarationModifiers, WellKnownSymbol, syntax};

use super::super::{
    ClosureSource, TypeId, TypeKind, closure_index, declares_a_class, is_static_member,
};
use super::{
    BinOp, Diagnostic, FUNCTION_PROTOTYPE_MEMBERS, FuncBuilder, HirType, Key, ManagedType, NodeId,
    OBJECT_PROTOTYPE_MEMBERS, OpKind, Question, Subject, ValueId,
};

const OWN: [&str; 2] = ["length", "name"];
const MIXED_PROTOTYPE: &str =
    "whether a function held by its signature has `prototype`, which depends on its kind";
const UNKNOWN_FUNCTION_KEY: &str = "a key whose presence depends on the function's declaration";

#[derive(Clone, Copy)]
pub(super) enum FunctionKeys {
    Plain { prototype: bool },
    Tagged { prototype: bool },
    Bound,
    Signature,
}

impl FunctionKeys {
    fn prototype(self, question: Question) -> Option<bool> {
        match self {
            Self::Plain { prototype } | Self::Tagged { prototype } => Some(prototype),
            Self::Bound if question == Question::Own => Some(false),
            Self::Bound | Self::Signature => None,
        }
    }

    fn names(self, question: Question) -> impl Iterator<Item = &'static str> {
        let visible = question != Question::Enumerable;
        OWN.into_iter()
            .filter(move |_| visible)
            .chain((self.prototype(question) == Some(true) && visible).then_some("prototype"))
            .chain(
                FUNCTION_PROTOTYPE_MEMBERS
                    .into_iter()
                    .chain(OBJECT_PROTOTYPE_MEMBERS.iter().copied())
                    .filter(move |_| question == Question::Member),
            )
    }

    fn complete(self, question: Question) -> bool {
        self.prototype(question).is_some()
            || matches!(self, Self::Bound) && question == Question::Enumerable
    }

    fn absent_names(question: Question) -> &'static [&'static str] {
        match question {
            Question::Own => &["arguments", "caller"],
            Question::Enumerable => &["arguments", "caller", "length", "name", "prototype"],
            Question::Member => &[],
        }
    }
}

impl FuncBuilder<'_> {
    pub(super) fn function_keys(&self, subject: Subject) -> Option<FunctionKeys> {
        let HirType::Managed(ManagedType::Object(ty)) = self.values[subject.value.0 as usize].ty
        else {
            return None;
        };
        if crate::hir::has_a_closure_body(ty) {
            return self.closure_keys(ty);
        }
        let is_token =
            (crate::hir::SYNTHETIC_CLASS_TOKENS..crate::hir::PROVIDED_ERRORS).contains(&ty.0);
        if (is_token || self.is_a_signature(ty)) && self.plain_class_for_keys(subject.node) {
            return Some(FunctionKeys::Plain { prototype: true });
        }
        self.is_call_signature(ty)
            .then_some(FunctionKeys::Signature)
    }

    fn closure_keys(&self, ty: TypeId) -> Option<FunctionKeys> {
        let closure = self.closures.get(closure_index(ty))?;
        match closure.source {
            ClosureSource::Authored
            | ClosureSource::Function
            | ClosureSource::Method { value: true } => {
                let modifiers = self.node(closure.node).modifiers;
                let generator = modifiers.contains(DeclarationModifiers::GENERATOR);
                if generator || modifiers.contains(DeclarationModifiers::ASYNC) {
                    return Some(FunctionKeys::Tagged {
                        prototype: generator,
                    });
                }
                let prototype = matches!(
                    self.kind_of(closure.node),
                    Some(syntax::FUNCTION_DECLARATION | syntax::FUNCTION_EXPRESSION)
                );
                Some(FunctionKeys::Plain { prototype })
            }
            ClosureSource::Bound => Some(FunctionKeys::Bound),
            _ => None,
        }
    }

    fn is_call_signature(&self, ty: TypeId) -> bool {
        let Some(TypeKind::Function(signature)) = self
            .snapshot
            .types
            .get(ty.0 as usize)
            .map(|record| &record.kind)
        else {
            return false;
        };
        !self.snapshot.signatures[signature.0 as usize].is_construct
    }

    /// Class statics have their own lowering. A class without any static
    /// elements or heritage has the same keys as an ordinary function.
    fn plain_class_for_keys(&self, receiver: NodeId) -> bool {
        let receiver = self.through_assertions(receiver);
        let class = if self.kind_of(receiver).is_some_and(declares_a_class) {
            receiver
        } else {
            let Some((class, _)) = self.static_class_reference(receiver) else {
                return false;
            };
            if self
                .name_node(class)
                .is_some_and(|name| super::super::reassigned_anywhere(self, name))
            {
                return false;
            }
            class
        };
        self.extends_operand(class).is_none()
            && self.class_decorator(class).is_none()
            && !self
                .children(class)
                .into_iter()
                .any(|member| is_static_member(self.snapshot, member))
    }

    /// The literal `in` path otherwise only visits the checker's members.
    /// Route callable receivers through the same key conversion as computed `in`.
    pub(in super::super) fn in_on_a_function(&self, node: NodeId) -> bool {
        let Some(ty) = self.read_type(node) else {
            return false;
        };
        self.is_call_signature(ty) || self.is_a_declared_class(ty)
    }

    pub(super) fn answer_function_key(
        &mut self,
        id: NodeId,
        subject: Subject,
        key: Key,
        question: Question,
        function: FunctionKeys,
    ) -> Result<ValueId, Diagnostic> {
        if question == Question::Member {
            self.require_member_receiver(id, subject, &key)?;
        }
        if let Key::Name(name) = &key {
            let has = function.names(question).any(|key| key == name);
            if has
                || function.complete(question)
                || FunctionKeys::absent_names(question).contains(&name.as_str())
            {
                return Ok(self.truth(id, has));
            }
            let reason = if name == "prototype" {
                MIXED_PROTOTYPE.to_owned()
            } else {
                format!(
                    "whether a function held by its signature or bound to a receiver has `{name}`"
                )
            };
            return Err(self.unsupported(id, &reason));
        }
        self.by_key(
            id,
            key,
            |lower, text| Ok(lower.function_has_text(id, text, question, function)),
            |lower, symbol| lower.function_has_symbol(id, function, question, symbol),
        )
    }

    fn function_has_text(
        &mut self,
        id: NodeId,
        text: ValueId,
        question: Question,
        function: FunctionKeys,
    ) -> ValueId {
        let mut names: Vec<_> = function.names(question).collect();
        if function.complete(question) {
            if names.is_empty() {
                return self.truth(id, false);
            }
            let position = self.place_among(id, text, names);
            return self.compare_position(id, BinOp::Ge, position, 0);
        }
        let present = i128::try_from(names.len()).expect("function keys fit in i128");
        names.extend(FunctionKeys::absent_names(question));
        let position = self.place_among(id, text, names);
        let unknown = self.compare_position(id, BinOp::Lt, position, 0);
        self.stop_when(id, unknown, UNKNOWN_FUNCTION_KEY);
        self.compare_position(id, BinOp::Lt, position, present)
    }

    fn function_has_symbol(
        &mut self,
        id: NodeId,
        function: FunctionKeys,
        question: Question,
        symbol: Option<TypeId>,
    ) -> Result<ValueId, Diagnostic> {
        if question != Question::Member && function.complete(question) {
            return Ok(self.truth(id, false));
        }
        let Some(symbol) = symbol else {
            let yes = self.truth(id, true);
            self.stop_when(id, yes, "a run-time symbol asked of a function by `in`");
            return Ok(self.truth(id, false));
        };
        let is = |key| self.snapshot.well_known_symbols.get(&key) == Some(&symbol);
        let has = question == Question::Member
            && (is(WellKnownSymbol::HasInstance)
                || is(WellKnownSymbol::ToStringTag)
                    && matches!(function, FunctionKeys::Tagged { .. }));
        if has || function.complete(question) {
            return Ok(self.truth(id, has));
        }
        Err(self.unsupported(
            id,
            "a symbol whose presence depends on the function's declaration",
        ))
    }

    pub(super) fn require_member_receiver(
        &mut self,
        id: NodeId,
        subject: Subject,
        key: &Key,
    ) -> Result<(), Diagnostic> {
        if matches!(
            self.values[subject.value.0 as usize].kind,
            OpKind::ClosureStatic
        ) {
            return Ok(());
        }
        let Some(absent) = self.absence_of(subject.node, subject.value) else {
            return Ok(());
        };
        let (missing, there) = (self.new_block(), self.new_block());
        self.branch_empty(absent, missing, there);
        self.switch_to(missing);
        let key = match key {
            Key::Name(name) => format!(" '{name}'"),
            _ => String::new(),
        };
        self.throw_provided_error(
            id,
            "TypeError",
            &format!(
                "Cannot use 'in' operator to search for{key} in a value that is not an object"
            ),
        )?;
        self.switch_to(there);
        Ok(())
    }
}
