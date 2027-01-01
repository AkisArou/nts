//! How a mismatch names the type a text was read as.

use nts_semantic_schema::{JsText, LiteralValue, TypeId, TypeKind};

use crate::hir::lower::FuncBuilder;
use crate::hir::lower::object_layouts::is_anonymous_shape;

/// A string literal as the program writes it. A lone surrogate, which no text
/// here can hold, is its escape, so two literals never read alike.
pub(super) fn string_literal(value: &JsText) -> String {
    if let Some(text) = value.as_utf8() {
        return format!("{text:?}");
    }
    let text: String = char::decode_utf16(value.utf16().iter().copied())
        .map(|unit| match unit {
            Ok(c) => c.escape_debug().to_string(),
            Err(lone) => format!("\\u{:04x}", lone.unpaired_surrogate()),
        })
        .collect();
    format!("\"{text}\"")
}

impl FuncBuilder<'_> {
    /// `ty` as TypeScript writes it: `number`, `Point[]`, `Point | null`,
    /// `Record<string, number>`. A type with no name is `an object
    /// type`. Only a type with a plan is asked for, so none is recursive.
    pub(super) fn json_type_spelled(&self, ty: TypeId) -> String {
        let ty = self.json_type(ty).unwrap_or(ty);
        let Some(kind) = self.snapshot.types.get(ty.0 as usize).map(|r| &r.kind) else {
            return "an object type".to_owned();
        };
        match kind {
            TypeKind::Any => "any".to_owned(),
            TypeKind::Unknown => "unknown".to_owned(),
            TypeKind::NonPrimitive => "object".to_owned(),
            TypeKind::Null => "null".to_owned(),
            TypeKind::Undefined => "undefined".to_owned(),
            TypeKind::Number => "number".to_owned(),
            TypeKind::String => "string".to_owned(),
            TypeKind::Boolean => "boolean".to_owned(),
            TypeKind::Literal(LiteralValue::Number(value)) => value.to_string(),
            TypeKind::Literal(LiteralValue::Boolean(value)) => value.to_string(),
            TypeKind::Literal(LiteralValue::String(value)) => string_literal(value),
            TypeKind::Array(element) => self.json_array_spelled(*element),
            TypeKind::Union(members) => {
                // The checker writes `boolean` as the two values it has.
                let truth = |id: &TypeId| {
                    matches!(
                        self.snapshot.types.get(id.0 as usize).map(|r| &r.kind),
                        Some(TypeKind::Literal(LiteralValue::Boolean(_)))
                    )
                };
                let both = members.iter().filter(|id| truth(id)).count() == 2;
                let mut every: Vec<String> = members
                    .iter()
                    .filter(|id| !(both && truth(id)))
                    .map(|&id| self.json_type_spelled(id))
                    .collect();
                if both {
                    every.push("boolean".to_owned());
                }
                // `null` last, as it is written.
                every.sort_by_key(|name| name == "null");
                every.join(" | ")
            }
            _ => self.json_object_spelled(ty),
        }
    }

    fn json_array_spelled(&self, element: TypeId) -> String {
        let element = self.json_type_spelled(element);
        if element.contains(" | ") {
            format!("({element})[]")
        } else {
            format!("{element}[]")
        }
    }

    /// An object type by its name, a dictionary by its entries' type, and a
    /// `ReadonlyArray` as the array it is.
    fn json_object_spelled(&self, ty: TypeId) -> String {
        if let Some(entry) = self
            .snapshot
            .index_signatures
            .get(&ty)
            .and_then(|signatures| signatures.first())
        {
            return format!("Record<string, {}>", self.json_type_spelled(entry.value));
        }
        self.name_of_type(ty)
            .filter(|name| !name.starts_with("__") && !is_anonymous_shape(self.snapshot, ty))
            .map_or_else(|| "an object type".to_owned(), str::to_owned)
    }
}
