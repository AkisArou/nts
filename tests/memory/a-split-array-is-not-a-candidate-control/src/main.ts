// The control for `a-split-array-is-not-a-candidate` gives the same holder and
// replacement helper a Knot[] in both calls. Knot can lead back to itself, so
// each array has a cyclic descriptor and releasing it above zero buffers it.

class Knot {
  next: Knot | null = null;
}

class Holder {
  items: Knot[];
  constructor(items: Knot[]) {
    this.items = items;
  }
}

let kept: Holder | null = null;

function replace(items: Knot[]): number {
  kept = new Holder(items);
  kept.items = [];
  const answer = items.length + kept.items.length;
  kept = null;
  return answer;
}

export function work(n: number): number {
  const first: Knot[] = n > 0 ? [new Knot()] : [];
  const second: Knot[] = n > 0 ? [new Knot()] : [];
  return replace(first) + replace(second);
}
