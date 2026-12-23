//! A set of dense graph indices (nodes or objects), iterated in ascending
//! order like the `BTreeSet` it replaces.
//!
//! Almost every set in the memory graph holds a handful of members: a value's
//! may-alias objects are bounded by the alias limit, and most nodes copy into
//! one or two others. A B-tree allocates a whole leaf for its first member, so
//! a few million one-member sets cost a leaf each. The first two members
//! fit in the set itself. Larger sets use a sorted vector; past
//! `VECTOR_LIMIT` members it becomes a B-tree, so a set that grows
//! without bound (the users of the outside object) keeps logarithmic updates.

use std::collections::BTreeSet;
use std::fmt;

/// Maximum size of a sorted vector before the set becomes a B-tree.
const VECTOR_LIMIT: usize = 16;

#[derive(Clone, Default)]
pub(super) enum IdSet {
    #[default]
    Empty,
    One(usize),
    Two([usize; 2]),
    Small(Vec<usize>),
    Large(BTreeSet<usize>),
}

impl IdSet {
    pub(super) const fn new() -> Self {
        Self::Empty
    }

    /// Insert `member`; whether it was absent.
    pub(super) fn insert(&mut self, member: usize) -> bool {
        match self {
            Self::Empty => {
                *self = Self::One(member);
                true
            }
            Self::One(first) => {
                if *first == member {
                    return false;
                }
                *self = Self::Two([(*first).min(member), (*first).max(member)]);
                true
            }
            Self::Two(members) => {
                let Err(at) = members.binary_search(&member) else {
                    return false;
                };
                let mut next = Vec::with_capacity(4);
                next.extend_from_slice(members);
                next.insert(at, member);
                *self = Self::Small(next);
                true
            }
            Self::Small(members) => match members.binary_search(&member) {
                Ok(_) => false,
                Err(at) if members.len() < VECTOR_LIMIT => {
                    members.insert(at, member);
                    true
                }
                Err(_) => {
                    let mut large: BTreeSet<usize> = members.drain(..).collect();
                    large.insert(member);
                    *self = Self::Large(large);
                    true
                }
            },
            Self::Large(members) => members.insert(member),
        }
    }

    /// Remove `member`; whether it was present.
    pub(super) fn remove(&mut self, member: &usize) -> bool {
        match self {
            Self::Empty => false,
            Self::One(only) if only == member => {
                *self = Self::Empty;
                true
            }
            Self::One(_) => false,
            Self::Two(members) => {
                let Ok(at) = members.binary_search(member) else {
                    return false;
                };
                *self = Self::One(members[1 - at]);
                true
            }
            Self::Small(members) => match members.binary_search(member) {
                Ok(at) => {
                    members.remove(at);
                    true
                }
                Err(_) => false,
            },
            Self::Large(members) => members.remove(member),
        }
    }

    pub(super) fn contains(&self, member: &usize) -> bool {
        match self {
            Self::Empty => false,
            Self::One(only) => only == member,
            Self::Two(members) => members.contains(member),
            Self::Small(members) => members.binary_search(member).is_ok(),
            Self::Large(members) => members.contains(member),
        }
    }

    pub(super) fn len(&self) -> usize {
        match self {
            Self::Empty => 0,
            Self::One(_) => 1,
            Self::Two(_) => 2,
            Self::Small(members) => members.len(),
            Self::Large(members) => members.len(),
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The least member.
    #[cfg(test)]
    pub(super) fn first(&self) -> Option<&usize> {
        self.iter().next()
    }

    pub(super) fn iter(&self) -> Iter<'_> {
        match self {
            Self::Empty => Iter::Small([].iter()),
            Self::One(member) => Iter::Small(std::slice::from_ref(member).iter()),
            Self::Two(members) => Iter::Small(members.iter()),
            Self::Small(members) => Iter::Small(members.iter()),
            Self::Large(members) => Iter::Large(members.iter()),
        }
    }
}

impl PartialEq for IdSet {
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len() && self.iter().eq(other.iter())
    }
}

impl Eq for IdSet {}

impl fmt::Debug for IdSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.iter()).finish()
    }
}

impl FromIterator<usize> for IdSet {
    fn from_iter<I: IntoIterator<Item = usize>>(members: I) -> Self {
        let mut set = Self::new();
        for member in members {
            set.insert(member);
        }
        set
    }
}

impl<const N: usize> From<[usize; N]> for IdSet {
    fn from(members: [usize; N]) -> Self {
        members.into_iter().collect()
    }
}

impl IntoIterator for IdSet {
    type Item = usize;
    type IntoIter = IntoIter;

    fn into_iter(self) -> Self::IntoIter {
        match self {
            Self::Empty => IntoIter::Empty,
            Self::One(member) => IntoIter::One(std::iter::once(member)),
            Self::Two(members) => IntoIter::Two(members.into_iter()),
            Self::Small(members) => IntoIter::Small(members.into_iter()),
            Self::Large(members) => IntoIter::Large(members.into_iter()),
        }
    }
}

pub(super) enum IntoIter {
    Empty,
    One(std::iter::Once<usize>),
    Two(std::array::IntoIter<usize, 2>),
    Small(std::vec::IntoIter<usize>),
    Large(std::collections::btree_set::IntoIter<usize>),
}

impl Iterator for IntoIter {
    type Item = usize;

    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Empty => None,
            Self::One(members) => members.next(),
            Self::Two(members) => members.next(),
            Self::Small(members) => members.next(),
            Self::Large(members) => members.next(),
        }
    }
}

impl<'a> IntoIterator for &'a IdSet {
    type Item = &'a usize;
    type IntoIter = Iter<'a>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

pub(super) enum Iter<'a> {
    Small(std::slice::Iter<'a, usize>),
    Large(std::collections::btree_set::Iter<'a, usize>),
}

impl<'a> Iterator for Iter<'a> {
    type Item = &'a usize;

    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Small(members) => members.next(),
            Self::Large(members) => members.next(),
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        match self {
            Self::Small(members) => members.size_hint(),
            Self::Large(members) => members.size_hint(),
        }
    }
}

impl DoubleEndedIterator for Iter<'_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        match self {
            Self::Small(members) => members.next_back(),
            Self::Large(members) => members.next_back(),
        }
    }
}

impl ExactSizeIterator for Iter<'_> {}

#[cfg(test)]
mod tests {
    use super::*;

    /// The set answers as the B-tree it replaces, in the same order, across
    /// the change of representation and back below it.
    #[test]
    fn it_answers_as_a_btree_set_across_its_representations() {
        let mut set = IdSet::new();
        let mut model = BTreeSet::new();
        let script: Vec<(bool, usize)> = (0..200usize)
            .map(|step| (step % 7 != 3, (step * 37) % 41))
            .collect();
        for (add, member) in script {
            if add {
                assert_eq!(set.insert(member), model.insert(member));
            } else {
                assert_eq!(set.remove(&member), model.remove(&member));
            }
            assert_eq!(set.len(), model.len());
            assert!(set.iter().eq(model.iter()));
            assert!(set.iter().rev().eq(model.iter().rev()));
            assert_eq!(set.contains(&member), model.contains(&member));
        }
        assert!(matches!(set, IdSet::Large(_)));
        assert_eq!(format!("{set:?}"), format!("{model:?}"));
        let small: IdSet = [2, 0, 1].into_iter().collect();
        assert!(matches!(small, IdSet::Small(_)));
        assert_eq!(small, IdSet::from([0, 1, 2]));
    }
}
