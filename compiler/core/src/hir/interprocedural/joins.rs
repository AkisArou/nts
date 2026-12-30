//! Replaceable joins. Leaves belong to individual writers, and a barrier
//! publishes the root only after every replacement for that epoch is in.

use std::collections::BTreeSet;

use super::Facts;

pub(super) type Node = usize;

#[derive(Clone, Copy)]
pub(super) struct Leaf {
    node: Node,
    offset: usize,
}

pub(super) struct Join {
    seed: Facts,
    leaves: usize,
    pub(super) outgoing: Vec<Leaf>,
    pub(super) outputs: Vec<usize>,
}

#[derive(Default)]
pub(super) struct Joins {
    pub(super) nodes: Vec<Join>,
}

impl Joins {
    pub(super) fn node(&mut self, seed: Facts) -> Node {
        let node = self.nodes.len();
        self.nodes.push(Join {
            seed,
            leaves: 0,
            outgoing: Vec::new(),
            outputs: Vec::new(),
        });
        node
    }

    pub(super) fn seed(&mut self, node: Node, fact: Facts) {
        let seed = &mut self.nodes[node].seed;
        *seed = seed.join(fact);
    }

    pub(super) fn leaf(&mut self, node: Node) -> Leaf {
        let join = &mut self.nodes[node];
        let offset = join.leaves;
        join.leaves += 1;
        Leaf { node, offset }
    }

    pub(super) fn connect(&mut self, from: Node, to: Node) {
        assert!(from < to, "join dependencies follow node order");
        let leaf = self.leaf(to);
        self.nodes[from].outgoing.push(leaf);
    }
}

/// A flat reduction for a few writers, or a binary reduction tree. Replacing
/// one writer of a popular slot or storage group takes logarithmic work.
struct Reduction {
    start: usize,
    writers: usize,
    first_leaf: usize,
    published: Option<Facts>,
}

pub(super) struct State<'a> {
    plan: &'a Joins,
    reductions: Vec<Reduction>,
    facts: Vec<Facts>,
    dirty: BTreeSet<Node>,
}

impl<'a> State<'a> {
    pub(super) fn new(plan: &'a Joins) -> Self {
        let mut size = 0;
        let reductions = plan
            .nodes
            .iter()
            .map(|join| {
                let writers = join.leaves;
                let first_leaf = if writers <= 4 { 0 } else { writers };
                let start = size;
                size += first_leaf + writers;
                Reduction {
                    start,
                    writers,
                    first_leaf,
                    published: None,
                }
            })
            .collect();
        Self {
            plan,
            reductions,
            facts: vec![Facts::BOTTOM; size],
            dirty: (0..plan.nodes.len()).collect(),
        }
    }

    pub(super) fn replace(&mut self, leaf: Leaf, fact: Facts) {
        let reduction = &self.reductions[leaf.node];
        let mut index = reduction.first_leaf + leaf.offset;
        let count = reduction.first_leaf + reduction.writers;
        let tree = &mut self.facts[reduction.start..reduction.start + count];
        if tree[index] == fact {
            return;
        }
        tree[index] = fact;
        if reduction.first_leaf != 0 {
            while index > 1 {
                index /= 2;
                let next = tree[index * 2].join(tree[index * 2 + 1]);
                if next == tree[index] {
                    return;
                }
                tree[index] = next;
            }
        }
        self.dirty.insert(leaf.node);
    }

    pub(super) fn raw(&self, node: Node) -> Facts {
        let reduction = &self.reductions[node];
        let seed = self.plan.nodes[node].seed;
        if reduction.first_leaf == 0 {
            self.facts[reduction.start..reduction.start + reduction.writers]
                .iter()
                .copied()
                .fold(seed, Facts::join)
        } else {
            seed.join(self.facts[reduction.start + 1])
        }
    }

    /// All sources precede their destinations. Each dirty root is reduced
    /// once, even if several of its writers changed in this epoch.
    pub(super) fn flush(&mut self, mut changed: impl FnMut(usize)) {
        while let Some(node) = self.dirty.pop_first() {
            let raw = self.raw(node);
            let published = &mut self.reductions[node].published;
            if *published == Some(raw) {
                continue;
            }
            *published = Some(raw);
            let join = &self.plan.nodes[node];
            for &leaf in &join.outgoing {
                self.replace(leaf, raw);
            }
            for &output in &join.outputs {
                changed(output);
            }
        }
    }
}
