//! Project compile policy and construct-specific emitted-runtime settings.

use nts_diagnostics::Diagnostic;
use nts_semantic_schema::{
    DeclarationModifiers, NodeData, NodeId, NodeKind, NodeRecord, SemanticSnapshot, syntax,
};

pub(super) fn rejections(snapshot: &SemanticSnapshot) -> Vec<Diagnostic> {
    let semantics = &snapshot.semantics;
    let strict = super::super::project_policy::strict_rejections(snapshot);
    if !strict.is_empty() {
        return strict;
    }
    if semantics.use_define_for_class_fields {
        return Vec::new();
    }
    let Some(field) = snapshot.nodes.iter().find(|node| {
        node.kind == NodeKind::Syntax(syntax::PROPERTY_DECLARATION) && is_emitted(snapshot, node)
    }) else {
        return Vec::new();
    };
    // The declaration's name is a direct child; its initializer and type
    // are never searched for a substitute spelling.
    let what = field_name(snapshot, field).map_or_else(
        || "a class field".to_owned(),
        |name| format!("class field `{name}`"),
    );
    vec![Diagnostic::error(
        "NTS1001",
        format!("{what} needs useDefineForClassFields: true (effective false)"),
        field.origin.location,
    )]
}

fn field_name<'a>(snapshot: &'a SemanticSnapshot, field: &NodeRecord) -> Option<&'a str> {
    let slot = nts_semantic_schema::children::properties(syntax::PROPERTY_DECLARATION)
        .iter()
        .position(|name| *name == "name")?;
    let NodeData::Children { present, .. } = field.data else {
        return None;
    };
    if present & (1 << slot) == 0 {
        return None;
    }
    let index = (present & ((1 << slot) - 1)).count_ones() as usize;
    let child = snapshot.nodes.get(field.children.get(index)?.0 as usize)?;
    child.text.as_ref().and_then(|text| text.as_utf8())
}

fn is_emitted(snapshot: &SemanticSnapshot, node: &NodeRecord) -> bool {
    if node.modifiers.contains(DeclarationModifiers::ABSTRACT) {
        return false;
    }
    if snapshot
        .sources
        .get(node.origin.location.file.0 as usize)
        .is_some_and(|source| {
            [".d.ts", ".d.mts", ".d.cts"]
                .iter()
                .any(|extension| source.uri.ends_with(extension))
        })
    {
        return false;
    }
    let mut at = Some(node);
    while let Some(node) = at {
        if node.modifiers.contains(DeclarationModifiers::DECLARE) {
            return false;
        }
        at = node
            .parent
            .and_then(|id: NodeId| snapshot.nodes.get(id.0 as usize));
    }
    true
}
