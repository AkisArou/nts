//! Indexed member selection for both readers of checked value shapes.

use rustc_hash::FxHashMap;

use crate::{MemberKind, PropertyKey, PropertyRecord, SemanticSnapshot, TypeId, TypeKind};

// Below this width, scanning once per key costs less than building and
// querying an index. A bounded scan also avoids allocating for narrow shapes.
const MAX_LINEAR_WIDTH: usize = 12;

#[derive(Debug)]
struct Members<'a> {
    named: &'a PropertyRecord,
    field: Option<&'a PropertyRecord>,
}

#[derive(Debug)]
pub(super) struct PropertyIndex<'a> {
    snapshot: &'a SemanticSnapshot,
    wide: FxHashMap<TypeId, FxHashMap<&'a PropertyKey, Members<'a>>>,
}

impl<'a> PropertyIndex<'a> {
    pub(super) fn new(snapshot: &'a SemanticSnapshot) -> Self {
        let mut wide = FxHashMap::default();
        for (index, record) in (0..=u32::MAX).zip(&snapshot.types) {
            let TypeKind::Object { properties } = &record.kind else {
                continue;
            };
            if properties.len() <= MAX_LINEAR_WIDTH {
                continue;
            }
            let mut members = FxHashMap::default();
            members.reserve(properties.len());
            for property in properties {
                let entry = members.entry(&property.name).or_insert(Members {
                    named: property,
                    field: None,
                });
                if property.kind == MemberKind::Field {
                    entry.field.get_or_insert(property);
                }
            }
            wide.insert(TypeId(index), members);
        }
        Self { snapshot, wide }
    }

    pub(super) fn named(&self, owner: TypeId, key: &PropertyKey) -> Option<&'a PropertyRecord> {
        if let Some(members) = self.wide.get(&owner) {
            return members.get(key).map(|member| member.named);
        }
        self.narrow(owner)?
            .iter()
            .find(|record| &record.name == key)
    }

    pub(super) fn field(&self, owner: TypeId, key: &PropertyKey) -> Option<&'a PropertyRecord> {
        if let Some(members) = self.wide.get(&owner) {
            return members.get(key).and_then(|member| member.field);
        }
        self.narrow(owner)?
            .iter()
            .find(|record| &record.name == key && record.kind == MemberKind::Field)
    }

    fn narrow(&self, owner: TypeId) -> Option<&'a [PropertyRecord]> {
        let TypeKind::Object { properties } = &self.snapshot.types.get(owner.0 as usize)?.kind
        else {
            return None;
        };
        Some(properties)
    }
}

#[cfg(test)]
mod tests {
    use nts_diagnostics::{Location, SourceId, Span};

    use super::*;
    use crate::value_transfers::{Carrier, Conversion, Place, projection::Projection};
    use crate::{
        DeclarationModifiers, NodeData, NodeId, NodeKind, NodeRecord, TypeRecord, origin::Origin,
        syntax,
    };

    fn node(kind: u16) -> NodeRecord {
        NodeRecord {
            kind: NodeKind::Syntax(kind),
            origin: Origin::source(Location {
                file: SourceId(0),
                span: Span::new(0, 0),
            }),
            parent: None,
            children: Vec::new(),
            symbol: None,
            flags: 0,
            modifiers: DeclarationModifiers::default(),
            native: None,
            data: NodeData::Children {
                present: 0,
                small: 0,
            },
            text: None,
        }
    }

    #[test]
    fn duplicate_names_keep_the_first_named_member_and_first_field_supplier() {
        let key = PropertyKey::Name("item".to_owned());
        let property = |name, ty, kind, declaration: Option<u32>| PropertyRecord {
            name,
            ty: TypeId(ty),
            readonly: true,
            optional: false,
            kind,
            declaration: declaration.map(NodeId),
            own: true,
        };
        let record = |kind| TypeRecord { kind, symbol: None };
        for extra_fields in [0, MAX_LINEAR_WIDTH] {
            let mut supplied = vec![
                property(key.clone(), 3, MemberKind::Method, Some(0)),
                property(key.clone(), 2, MemberKind::Field, Some(1)),
                property(key.clone(), 3, MemberKind::Field, Some(2)),
            ];
            supplied.extend((0..extra_fields).map(|field| {
                property(
                    PropertyKey::Name(format!("extra{field}")),
                    3,
                    MemberKind::Field,
                    None,
                )
            }));
            let snapshot = SemanticSnapshot {
                types: vec![
                    record(TypeKind::Object {
                        properties: supplied,
                    }),
                    record(TypeKind::Object {
                        properties: vec![property(key.clone(), 2, MemberKind::Field, Some(3))],
                    }),
                    record(TypeKind::String),
                    record(TypeKind::Number),
                ],
                nodes: [
                    syntax::METHOD_DECLARATION,
                    syntax::PROPERTY_DECLARATION,
                    syntax::PROPERTY_DECLARATION,
                    syntax::PROPERTY_DECLARATION,
                    syntax::OBJECT_LITERAL_EXPRESSION,
                    syntax::OBJECT_LITERAL_EXPRESSION,
                ]
                .into_iter()
                .map(node)
                .collect(),
                ..SemanticSnapshot::default()
            };
            let index = PropertyIndex::new(&snapshot);
            assert_eq!(
                index
                    .named(TypeId(0), &key)
                    .and_then(|member| member.declaration),
                Some(NodeId(0))
            );

            let mut projection = Projection::new(&snapshot, &index, |_, _| Some(true));
            projection.transfer(
                Place::Expression(NodeId(4)),
                Some(TypeId(0)),
                Carrier {
                    place: Place::Expression(NodeId(5)),
                    ty: TypeId(1),
                },
                NodeId(5),
                Conversion::Checked,
            );
            let graph = projection.finish();
            graph.validate(&snapshot).expect("owned endpoints");
            let field = Carrier {
                place: Place::Binding(NodeId(3)),
                ty: TypeId(2),
            };
            let [edge] = graph.into[&field].as_slice() else {
                panic!("expected one field supplier");
            };
            assert_eq!(
                edge.from,
                Some(Carrier {
                    place: Place::Binding(NodeId(1)),
                    ty: TypeId(2)
                })
            );
        }
    }
}
