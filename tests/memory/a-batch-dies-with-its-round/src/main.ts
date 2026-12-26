// A batch of pairs built in an array, read and dropped once a round.
//
// The release-acyclic shape. Every pair, both its leaves, the array and the
// array's grown storage die at the end of their round, so the memory analysis
// proves the round a cohort (`hir::memory`'s cohort proof) and one region per
// round holds all of it. The control keeps each round's first pair past it.

class Leaf {
  value: number;
  constructor(value: number) {
    this.value = value;
  }
}

class Pair {
  left: Leaf;
  right: Leaf;
  constructor(left: Leaf, right: Leaf) {
    this.left = left;
    this.right = right;
  }
}

export function work(n: number): number {
  let total = 0;
  for (let round = 0; round < 4; round++) {
    const xs: Pair[] = [];
    for (let i = 0; i < 8 + (n & 1); i++) {
      xs.push(new Pair(new Leaf(round + i), new Leaf(round - i)));
    }
    for (let i = 0; i < xs.length; i++) {
      total = total + xs[i]!.left.value + xs[i]!.right.value;
    }
  }
  return total;
}
