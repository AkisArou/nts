//! Weak points-to classes usually retain their originating activation.

use std::collections::BTreeMap;

use super::{Graph, Node, Object};

/// A broad reference can flow through many contexts and ABI adapters. The
/// allocation scopes it carries must have a bound independent of program
/// size, just as the precise allocation IDs in any one scope do.
pub(super) const MAX_ACTIVATION_PARTITIONS: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Scope {
    Unqualified,
    Allocation(usize),
    External(usize),
    Shared,
}

#[derive(Debug, Clone)]
pub(super) enum Weak {
    One(Scope, Object),
    Many(BTreeMap<Scope, Object>),
}

impl Weak {
    pub(super) fn get(&self, scope: Scope) -> Option<Object> {
        match self {
            Self::One(only, object) => {
                (*only == scope || *only == Scope::Shared).then_some(*object)
            }
            Self::Many(classes) => classes.get(&scope).copied(),
        }
    }

    fn add_scope(&mut self, scope: Scope, object: Object) -> Option<Object> {
        if let Some(previous) = self.get(scope) {
            return Some(previous);
        }
        match self {
            Self::One(only, first) => {
                *self = Self::Many(BTreeMap::from([(*only, *first), (scope, object)]));
            }
            Self::Many(classes) => {
                classes.insert(scope, object);
            }
        }
        None
    }

    fn len(&self) -> usize {
        match self {
            Self::One(..) => 1,
            Self::Many(classes) => classes.len(),
        }
    }
}

impl Graph {
    pub(super) fn scope(&self, object: Object) -> Scope {
        let info = &self.objects[object];
        if !self.lifetime_scopes {
            Scope::Unqualified
        } else if self.shared_scopes[object] {
            Scope::Shared
        } else if info.site.is_some() {
            Scope::Allocation(info.context)
        } else {
            Scope::External(info.context)
        }
    }

    pub(super) fn make_weak(&mut self, value: Node, class: Object) {
        let scope = self.scope(class);
        if let Some(weak) = &mut self.values[value].weak {
            if let Some(previous) = weak.get(scope) {
                if previous != class {
                    self.unions.push((previous, class));
                }
            } else if scope == Scope::Shared || weak.len() >= MAX_ACTIVATION_PARTITIONS {
                self.share_scopes(value, class);
            } else {
                weak.add_scope(scope, class);
                self.changed(value, 1);
            }
            return;
        }

        let mut weak = Weak::One(scope, class);
        for &other in &self.values[value].objects {
            if other == class || self.sentinels[other] {
                continue;
            }
            let scope = self.scope(other);
            if scope == Scope::Shared {
                self.share_scopes(value, other);
                return;
            }
            if let Some(previous) = weak.add_scope(scope, other) {
                self.unions.push((previous, other));
            }
        }
        let partitions = weak.len();
        if scope == Scope::Shared || partitions > MAX_ACTIVATION_PARTITIONS {
            self.share_scopes(value, class);
        } else {
            self.values[value].weak = Some(Box::new(weak));
            self.changed(value, partitions);
        }
    }

    /// Widen a row whose may-alias scopes overflow. Holding edges follow the
    /// resulting class, and lifetime propagation joins the original bounds of
    /// every member before it publishes each member's home.
    fn share_scopes(&mut self, value: Node, class: Object) {
        self.values[value].weak = Some(Box::new(Weak::One(Scope::Shared, class)));
        for &other in &self.values[value].objects {
            if other != class && !self.sentinels[other] {
                self.unions.push((class, other));
            }
        }
        self.changed(value, 1);
    }
}
