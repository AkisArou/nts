//! The primitive wrappers are ordinary managed objects with one immutable
//! internal slot. The payload has its native representation.

use super::primitive_conversion::PrimitiveHint;
use super::{
    Diagnostic, Field, FuncBuilder, HirType, Layout, ManagedType, NodeId, OpKind, PropertyKey,
    TypeId, ValueId,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Wrapper {
    Number,
    String,
    Boolean,
}

impl Wrapper {
    pub(super) fn named(name: &str) -> Option<Self> {
        match name {
            "Number" => Some(Self::Number),
            "String" => Some(Self::String),
            "Boolean" => Some(Self::Boolean),
            _ => None,
        }
    }

    pub(super) fn of(ty: TypeId) -> Option<Self> {
        match ty.0 {
            crate::hir::NUMBER_WRAPPER => Some(Self::Number),
            crate::hir::STRING_WRAPPER => Some(Self::String),
            crate::hir::BOOLEAN_WRAPPER => Some(Self::Boolean),
            _ => None,
        }
    }

    pub(super) fn type_id(self) -> TypeId {
        TypeId(match self {
            Self::Number => crate::hir::NUMBER_WRAPPER,
            Self::String => crate::hir::STRING_WRAPPER,
            Self::Boolean => crate::hir::BOOLEAN_WRAPPER,
        })
    }

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Number => "Number",
            Self::String => "String",
            Self::Boolean => "Boolean",
        }
    }

    pub(super) fn payload(self) -> HirType {
        match self {
            Self::Number => HirType::NUMBER,
            Self::String => HirType::Managed(ManagedType::String),
            Self::Boolean => HirType::Bool,
        }
    }

    pub(super) fn formatter(self) -> Option<&'static str> {
        match self {
            Self::Number => Some("nts_number_to_string"),
            Self::String => None,
            Self::Boolean => Some("nts_bool_to_string"),
        }
    }

    pub(super) fn layout(self, ty: TypeId) -> Layout {
        Layout {
            types: vec![ty],
            name: self.name().to_owned(),
            fields: vec![Field {
                name: PropertyKey::Private(format!("#@{}Data", self.name())),
                ty: self.payload(),
                readonly: true,
                declared_by: None,
                written: None,
            }],
            base: None,
            interfaces: Vec::new(),
            methods: std::collections::BTreeMap::new(),
        }
    }

    fn initial(self) -> OpKind {
        match self {
            Self::Number => OpKind::ConstFloat(0.0),
            Self::String => OpKind::ConstString("".into()),
            Self::Boolean => OpKind::ConstBool(false),
        }
    }
}

impl FuncBuilder<'_> {
    pub(super) fn require_layout_property_names(
        &self,
        site: NodeId,
        ty: TypeId,
    ) -> Result<(), Diagnostic> {
        if Wrapper::of(ty) == Some(Wrapper::String) {
            return Err(self.unsupported(site, "property reflection on a boxed String"));
        }
        Ok(())
    }

    pub(super) fn lower_primitive_wrapper(
        &mut self,
        site: NodeId,
        wrapper: Wrapper,
    ) -> Result<ValueId, Diagnostic> {
        let arguments = self.arguments_of(site);
        let values = arguments
            .iter()
            .map(|&argument| self.lower_expecting(argument, &HirType::Erased))
            .collect::<Result<Vec<_>, _>>()?;
        let origin = self.origin(site);
        let payload = if let Some((source, value)) =
            arguments.first().copied().zip(values.first().copied())
        {
            match wrapper {
                Wrapper::Number => self.coerce_explicit_number(site, source, value)?,
                Wrapper::String => self.as_implicit_string_at(site, source, value)?,
                Wrapper::Boolean => self.truthy(site, value),
            }
        } else {
            self.push(wrapper.initial(), wrapper.payload(), origin.clone())
        };
        self.allocate_primitive_wrapper(site, wrapper, payload)
    }

    pub(super) fn allocate_primitive_wrapper(
        &mut self,
        site: NodeId,
        wrapper: Wrapper,
        payload: ValueId,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(site);
        let ty = wrapper.type_id();
        let payload = self.coerce(payload, &wrapper.payload(), site)?;
        self.layout_of(site, ty)?;
        let object = self.allocate(HirType::Managed(ManagedType::Object(ty)), &origin);
        self.push(
            OpKind::FieldSet {
                object,
                field: 0,
                value: payload,
            },
            HirType::Void,
            origin,
        );
        Ok(object)
    }

    pub(super) fn wrapper_primitive(
        &mut self,
        site: NodeId,
        receiver: ValueId,
        wrapper: Wrapper,
        hint: PrimitiveHint,
    ) -> Result<ValueId, Diagnostic> {
        let origin = self.origin(site);
        let value = self.push(
            OpKind::FieldGet {
                object: receiver,
                field: 0,
            },
            wrapper.payload(),
            origin,
        );
        if hint == PrimitiveHint::String {
            self.as_string(site, value)
        } else {
            Ok(value)
        }
    }

    pub(super) fn wrapper_method(
        &mut self,
        site: NodeId,
        receiver: ValueId,
        wrapper: Wrapper,
        member: NodeId,
        arguments: &[NodeId],
    ) -> Option<Result<ValueId, Diagnostic>> {
        let property = self.literal_name(member)?;
        let hint = match property.as_str() {
            "valueOf" => PrimitiveHint::Default,
            "toString" if arguments.is_empty() => PrimitiveHint::String,
            _ => return None,
        };
        Some((|| {
            for &argument in arguments {
                self.lower_expecting(argument, &HirType::Erased)?;
            }
            self.wrapper_primitive(site, receiver, wrapper, hint)
        })())
    }
}
