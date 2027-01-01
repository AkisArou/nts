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
    /// `Record<string, number>`. A recursive back edge uses the alias's name
    /// or says that the type is recursive.
    pub(super) fn json_type_spelled(&self, ty: TypeId) -> String {
        self.spell_json_type(ty, &mut Vec::new())
    }

    fn spell_json_type(&self, ty: TypeId, path: &mut Vec<TypeId>) -> String {
        let ty = self.json_type(ty).unwrap_or(ty);
        if path.contains(&ty) {
            return self
                .json_type_name(ty)
                .unwrap_or("a recursive type")
                .to_owned();
        }
        let Some(kind) = self.snapshot.types.get(ty.0 as usize).map(|r| &r.kind) else {
            return "an object type".to_owned();
        };
        path.push(ty);
        let answer = match kind {
            TypeKind::Any => "any".to_owned(),
            TypeKind::Unknown => "unknown".to_owned(),
            TypeKind::NonPrimitive => "object".to_owned(),
            TypeKind::Null => "null".to_owned(),
            TypeKind::Undefined => "undefined".to_owned(),
            TypeKind::Number => "number".to_owned(),
            TypeKind::BigInt => "bigint".to_owned(),
            TypeKind::String => "string".to_owned(),
            TypeKind::Boolean => "boolean".to_owned(),
            TypeKind::Literal(LiteralValue::Number(value)) => value.to_string(),
            TypeKind::Literal(LiteralValue::BigInt(value)) => format!("{value}n"),
            TypeKind::Literal(LiteralValue::Boolean(value)) => value.to_string(),
            TypeKind::Literal(LiteralValue::String(value)) => string_literal(value),
            TypeKind::Array(element) => self.json_array_spelled(*element, path),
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
                    .map(|&id| self.spell_json_type(id, path))
                    .collect();
                if both {
                    every.push("boolean".to_owned());
                }
                // `null` last, as it is written.
                every.sort_by_key(|name| name == "null");
                every.join(" | ")
            }
            _ => self.json_object_spelled(ty, path),
        };
        path.pop();
        answer
    }

    fn json_array_spelled(&self, element: TypeId, path: &mut Vec<TypeId>) -> String {
        let element = self.spell_json_type(element, path);
        if element.contains(" | ") {
            format!("({element})[]")
        } else {
            format!("{element}[]")
        }
    }

    /// An object type by its name, a dictionary by its entries' type, and a
    /// `ReadonlyArray` as the array it is.
    fn json_object_spelled(&self, ty: TypeId, path: &mut Vec<TypeId>) -> String {
        if let Some(entry) = self
            .snapshot
            .index_signatures
            .get(&ty)
            .and_then(|signatures| signatures.first())
        {
            return format!(
                "Record<string, {}>",
                self.spell_json_type(entry.value, path)
            );
        }
        self.json_type_name(ty)
            .unwrap_or("an object type")
            .to_owned()
    }

    fn json_type_name(&self, ty: TypeId) -> Option<&str> {
        self.name_of_type(ty)
            .filter(|name| !name.starts_with("__") && !is_anonymous_shape(self.snapshot, ty))
    }
}
