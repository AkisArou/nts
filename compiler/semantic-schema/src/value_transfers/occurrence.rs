//! A carrier of an authored value at a checked program site.

use serde::{Deserialize, Serialize};

use crate::{NodeId, SemanticSnapshot, TypeId, syntax, walk};

/// A checked type describes a value at one of these sites. Several sites can
/// share the same type without exchanging values.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum Place {
    Expression(NodeId),
    Binding(NodeId),
    Argument(NodeId, usize),
    Result(NodeId),
    UnresolvedResult(NodeId),
    Receiver(NodeId),
    Key(NodeId),
    Element(NodeId),
    IteratorElement(NodeId),
}

impl Place {
    #[must_use]
    pub fn owner(self) -> NodeId {
        match self {
            Self::Expression(at)
            | Self::Binding(at)
            | Self::Argument(at, _)
            | Self::Result(at)
            | Self::UnresolvedResult(at)
            | Self::Receiver(at)
            | Self::Key(at)
            | Self::Element(at)
            | Self::IteratorElement(at) => at,
        }
    }

    /// The stored payload of an occurrence. Once visiting a payload, its
    /// own suppliers determine the next container occurrence.
    pub(super) fn element(self) -> Option<Self> {
        match self {
            Self::Expression(at)
            | Self::Binding(at)
            | Self::Result(at)
            | Self::UnresolvedResult(at)
            | Self::Receiver(at) => Some(Self::Element(at)),
            _ => None,
        }
    }

    pub(super) fn has_checked_owner(self, snapshot: &SemanticSnapshot) -> bool {
        let Some(kind) = walk::kind_of(snapshot, self.owner()) else {
            return false;
        };
        let invocation = syntax::is_call_expression(kind)
            || matches!(
                kind,
                syntax::NEW_EXPRESSION | syntax::TAGGED_TEMPLATE_EXPRESSION
            );
        match self {
            Self::Argument(at, _) | Self::UnresolvedResult(at) => {
                invocation && snapshot.call_targets.contains_key(&at)
            }
            Self::Binding(at) if kind == syntax::BINARY_EXPRESSION => {
                // The checker can declare an inferred own property at its
                // first member assignment, including an indexed assignment.
                walk::child(snapshot, at, "operatorToken")
                    .and_then(|operator| walk::kind_of(snapshot, operator))
                    == Some(syntax::EQUALS_TOKEN)
                    && walk::child(snapshot, at, "left").is_some_and(|target| {
                        matches!(
                            walk::kind_of(snapshot, target),
                            Some(
                                syntax::PROPERTY_ACCESS_EXPRESSION
                                    | syntax::ELEMENT_ACCESS_EXPRESSION
                            )
                        )
                    })
            }
            Self::Binding(_) => matches!(
                kind,
                syntax::VARIABLE_DECLARATION
                    | syntax::PARAMETER
                    | syntax::BINDING_ELEMENT
                    | syntax::PROPERTY_DECLARATION
                    | syntax::PROPERTY_SIGNATURE
                    | syntax::PROPERTY_ASSIGNMENT
                    | syntax::SHORTHAND_PROPERTY_ASSIGNMENT
                    | syntax::METHOD_DECLARATION
                    | syntax::METHOD_SIGNATURE
                    | syntax::FUNCTION_DECLARATION
                    | syntax::CLASS_DECLARATION
                    | syntax::ENUM_DECLARATION
                    | syntax::MODULE_DECLARATION
                    | syntax::IMPORT_EQUALS_DECLARATION
                    | syntax::EXPORT_ASSIGNMENT
                    | syntax::NAMESPACE_EXPORT
                    | syntax::EXPORT_SPECIFIER
                    | syntax::GET_ACCESSOR
                    | syntax::SET_ACCESSOR
                    | syntax::ENUM_MEMBER
            ),
            Self::Result(_) | Self::Receiver(_) => {
                invocation
                    || matches!(
                        kind,
                        syntax::FUNCTION_DECLARATION
                            | syntax::FUNCTION_EXPRESSION
                            | syntax::ARROW_FUNCTION
                            | syntax::GET_ACCESSOR
                            | syntax::SET_ACCESSOR
                            | syntax::METHOD_DECLARATION
                            | syntax::METHOD_SIGNATURE
                            | syntax::CONSTRUCTOR
                    )
            }
            Self::Expression(_) | Self::Element(_) | Self::Key(_) | Self::IteratorElement(_) => {
                true
            }
        }
    }
}

/// A particular checked arm of a value. Type identity determines which arms
/// can transfer between places. Only the place identifies the value.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Carrier {
    pub place: Place,
    pub ty: TypeId,
}
