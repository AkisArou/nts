//! A single matcher descriptor per pattern and flags in the generated module.

use nts_core::hir::{
    JsText, OpKind, Program,
    regexp::{Matcher, Step},
};
use std::collections::{BTreeMap, BTreeSet};

/// Continuations that can be restored by a backtracking choice.
#[must_use]
pub fn resume_points(matcher: &Matcher) -> BTreeSet<usize> {
    matcher
        .steps
        .iter()
        .filter_map(|step| match *step {
            Step::Choice { second, .. } => Some(second),
            Step::Repeat {
                greedy, body, next, ..
            } => Some(if greedy { next } else { body }),
            _ => None,
        })
        .collect()
}

#[derive(Debug)]
pub struct Pool<'a> {
    matchers: Vec<&'a Matcher>,
    indices: BTreeMap<(&'a JsText, u8), usize>,
}

impl<'a> Pool<'a> {
    #[must_use]
    pub fn new(program: &'a Program) -> Self {
        let by_key: BTreeMap<_, _> = program
            .funcs
            .iter()
            .flat_map(|func| &func.values)
            .filter_map(|op| match &op.kind {
                OpKind::RegExpMatcher(matcher) => {
                    Some(((&matcher.source, matcher.flags), matcher.as_ref()))
                }
                _ => None,
            })
            .collect();
        let mut matchers = Vec::new();
        let mut indices = BTreeMap::new();
        for (key, matcher) in by_key {
            indices.insert(key, matchers.len());
            matchers.push(matcher);
        }
        Self { matchers, indices }
    }

    pub fn iter(&self) -> impl Iterator<Item = (usize, &'a Matcher)> + '_ {
        self.matchers.iter().copied().enumerate()
    }

    #[must_use]
    pub fn index(&self, matcher: &Matcher) -> usize {
        self.indices[&(&matcher.source, matcher.flags)]
    }
}
