// The batch of `a-batch-dies-with-its-round`, with one difference: each
// round's first pair is carried into the next round, so no round's objects
// all die together and every one stays on the counted heap.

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
  let kept = new Pair(new Leaf(0), new Leaf(0));
  for (let round = 0; round < 4; round++) {
    const xs: Pair[] = [];
    for (let i = 0; i < 8 + (n & 1); i++) {
      xs.push(new Pair(new Leaf(round + i), new Leaf(round - i)));
    }
    for (let i = 0; i < xs.length; i++) {
      total = total + xs[i]!.left.value + xs[i]!.right.value;
    }
    total = total + kept.left.value;
    kept = xs[0]!;
  }
  return total + kept.right.value;
}
