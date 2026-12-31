//! The closed list of names an object's key is looked up in.

use nts_semantic_schema::JsText;

/// The distinct property names [`super::OpKind::KeyIndex`] answers a position
/// in. A position is the same number everywhere: in the operation's answer, in
/// the branches lowering makes from it, and in the table a backend emits.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct KeyNames(Vec<JsText>);

impl KeyNames {
    /// `names` in their order, each kept once.
    #[must_use]
    pub fn new(names: impl IntoIterator<Item = JsText>) -> Self {
        let mut seen = rustc_hash::FxHashSet::default();
        Self(
            names
                .into_iter()
                .filter(|name| seen.insert(name.clone()))
                .collect(),
        )
    }

    #[must_use]
    pub fn names(&self) -> &[JsText] {
        &self.0
    }

    /// Where `key` is in the list, as the operation answers it: -1 for a key
    /// that is not there.
    #[must_use]
    pub fn position(&self, key: &JsText) -> i128 {
        self.0
            .iter()
            .position(|name| name == key)
            .and_then(|at| i128::try_from(at).ok())
            .unwrap_or(-1)
    }
}

#[cfg(test)]
mod tests {
    use super::KeyNames;

    #[test]
    fn a_name_has_one_position_and_a_missing_key_has_none() {
        let names = KeyNames::new(["a", "", "b", "a"].map(Into::into));
        assert_eq!(names.names().len(), 3);
        assert_eq!(names.position(&"".into()), 1);
        assert_eq!(names.position(&"b".into()), 2);
        assert_eq!(names.position(&"c".into()), -1);
    }
}
