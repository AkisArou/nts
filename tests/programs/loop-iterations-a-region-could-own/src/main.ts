// Which loop iterations a region could own (`hir::memory`'s cohorts), each
// beside a control that differs from it in one thing. A region owns what one
// iteration makes when all of it dies together at the iteration's end: it
// outlives nothing, holds and is held by nothing else, and the heap would not
// have freed any of it sooner. Each control opens one route out of the
// iteration, and the analysis must see it.
// `compiler/core/tests/cohort_sites.rs` asserts each verdict; here node checks
// that the program means what it says.

// At least two and at most this many pairs a batch, whatever the pool
// passes: each arm reads the batch's first two pairs.
const BOUND = 64;

function bounded(count: number): number {
  return count >= 2 && count < BOUND ? count | 0 : 8;
}

class Leaf {
  constructor(public value: number) {}
}

class Pair {
  constructor(
    public left: Leaf,
    public right: Leaf,
  ) {}
}

class ConditionalPair {
  left!: Leaf;
  right: Leaf;

  constructor(left: Leaf, right: Leaf, keepLeft: boolean) {
    if (keepLeft) this.left = left;
    this.right = right;
  }
}

class Holder {
  batch: Pair[] = [];
}

let lastBatch: Pair[] = [];
let reacted = 0;

// Each round's batch is built, read and dropped: the round's region owns it.
export function readsEachBatch(count: number): number {
  const size = bounded(count);
  let total = 0;
  for (let round = 0; round < 4; round++) {
    const xs: Pair[] = [];
    for (let i = 0; i < size; i++) {
      xs.push(new Pair(new Leaf(round + i), new Leaf(round - i)));
    }
    for (let i = 0; i < xs.length; i++) {
      total = (total + xs[i]!.left.value + xs[i]!.right.value) | 0;
    }
  }
  return total;
}

// The same batch as readsEachBatch, but the left leaf can die in the constructor.
export function skipsOneLeafStore(count: number): number {
  const size = bounded(count);
  let total = 0;
  for (let round = 0; round < 4; round++) {
    const xs: ConditionalPair[] = [];
    for (let i = 0; i < size; i++) {
      xs.push(new ConditionalPair(new Leaf(round + i), new Leaf(round - i), (i & 1) === 0));
    }
    for (let i = 0; i < xs.length; i++) {
      total = (total + xs[i]!.right.value + ((i & 1) === 0 ? xs[i]!.left.value : 0)) | 0;
    }
  }
  return total;
}

function rejectsOddIndex(index: number): void {
  if ((index & 1) !== 0) throw new RangeError("skip pair");
}

function beforeStore(index: number): void {
  rejectsOddIndex(index);
}

// The exceptional edge through beforeStore skips the append but continues
// building the same batch, so it cannot reset the batch's region.
export function catchesBeforeStore(count: number): number {
  const size = bounded(count);
  let total = 0;
  for (let round = 0; round < 4; round++) {
    const xs: Pair[] = [];
    for (let i = 0; i < size; i++) {
      const pair = new Pair(new Leaf(round + i), new Leaf(round - i));
      try {
        beforeStore(i);
        xs.push(pair);
      } catch {
        total++;
      }
    }
    for (let i = 0; i < xs.length; i++) {
      total = (total + xs[i]!.left.value + xs[i]!.right.value) | 0;
    }
  }
  return total;
}

// The raise through beforeStore leaves the batch before its append and is
// caught after the rounds, so the activation goes on: the fence on the call
// keeps every site of the batch on the heap.
export function catchesAfterTheRounds(count: number): number {
  const size = bounded(count);
  let total = 0;
  try {
    for (let round = 0; round < 4; round++) {
      const xs: Pair[] = [];
      for (let i = 0; i < size; i++) {
        const pair = new Pair(new Leaf(round + i), new Leaf(round - i));
        beforeStore(i);
        xs.push(pair);
      }
      for (let i = 0; i < xs.length; i++) {
        total = (total + xs[i]!.left.value + xs[i]!.right.value) | 0;
      }
    }
  } catch {
    total++;
  }
  return total;
}

// Both arms reach the append. The retention proof only certifies a store
// in the allocating block, so a store after this join stays on the heap.
export function joinsBeforeStore(count: number): number {
  const size = bounded(count);
  let total = 0;
  for (let round = 0; round < 4; round++) {
    const xs: Pair[] = [];
    for (let i = 0; i < size; i++) {
      const pair = new Pair(new Leaf(round + i), new Leaf(round - i));
      if ((i & 1) === 0) total = (total + round) | 0;
      else total = (total - i) | 0;
      xs.push(pair);
    }
    for (let i = 0; i < xs.length; i++) {
      total = (total + xs[i]!.left.value + xs[i]!.right.value) | 0;
    }
  }
  return total;
}

// The first array's whole batch can die before the second array is built.
export function dropsIndependentBatches(count: number): number {
  const size = bounded(count);
  let total = 0;
  for (let round = 0; round < 4; round++) {
    const first: Leaf[] = [];
    for (let i = 0; i < size; i++) first.push(new Leaf(round + i));
    for (let i = 0; i < first.length; i++) total = (total + first[i]!.value) | 0;

    const second: Leaf[] = [];
    for (let i = 0; i < size; i++) second.push(new Leaf(round - i));
    for (let i = 0; i < second.length; i++) total = (total + second[i]!.value) | 0;
  }
  return total;
}

// A throw out of the middle of a batch leaves its round: the region is given
// back on that path once, as on the normal one.
export function stopsInsideABatch(count: number): number {
  const size = bounded(count);
  let total = 0;
  try {
    for (let round = 0; round < 4; round++) {
      const xs: Pair[] = [];
      for (let i = 0; i < size; i++) {
        if (round === 2 && i === size - 1) throw new RangeError("stop");
        xs.push(new Pair(new Leaf(round + i), new Leaf(round - i)));
      }
      for (let i = 0; i < xs.length; i++) {
        total = (total + xs[i]!.left.value + xs[i]!.right.value) | 0;
      }
    }
  } catch (_) {
    total = (total + 1000) | 0;
  }
  return total;
}

// A pair of the batch is carried into the next round.
export function carriesAPairOver(count: number): number {
  const size = bounded(count);
  let total = 0;
  let kept = new Pair(new Leaf(0), new Leaf(0));
  for (let round = 0; round < 4; round++) {
    const xs: Pair[] = [];
    for (let i = 0; i < size; i++) {
      xs.push(new Pair(new Leaf(round + i), new Leaf(round - i)));
    }
    total = (total + kept.left.value) | 0;
    kept = xs[0]!;
  }
  return (total + kept.right.value) | 0;
}

// The batch is kept in a module binding past its round.
export function keepsTheBatchInAModuleBinding(count: number): number {
  const size = bounded(count);
  let total = 0;
  for (let round = 0; round < 4; round++) {
    const xs: Pair[] = [];
    for (let i = 0; i < size; i++) {
      xs.push(new Pair(new Leaf(round + i), new Leaf(round - i)));
    }
    lastBatch = xs;
  }
  for (let i = 0; i < lastBatch.length; i++) {
    total = (total + lastBatch[i]!.left.value) | 0;
  }
  return total;
}

// The batch is stored in a map made before the loop.
export function keepsTheBatchInAMap(count: number): number {
  const size = bounded(count);
  const seen = new Map<number, Pair[]>();
  for (let round = 0; round < 4; round++) {
    const xs: Pair[] = [];
    for (let i = 0; i < size; i++) {
      xs.push(new Pair(new Leaf(round + i), new Leaf(round - i)));
    }
    seen.set(round, xs);
  }
  let total = 0;
  for (const [, xs] of seen) {
    total = (total + xs[0]!.left.value) | 0;
  }
  return total;
}

// The batch is stored in a field of an object made before the loop.
export function keepsTheBatchInAnOlderField(count: number): number {
  const size = bounded(count);
  const holder = new Holder();
  for (let round = 0; round < 4; round++) {
    const xs: Pair[] = [];
    for (let i = 0; i < size; i++) {
      xs.push(new Pair(new Leaf(round + i), new Leaf(round - i)));
    }
    holder.batch = xs;
  }
  return holder.batch.length + holder.batch[0]!.right.value;
}

// A closure capturing the batch is returned from the round's last iteration.
function makesAReader(size: number): () => number {
  for (let round = 0; ; round++) {
    const xs: Pair[] = [];
    for (let i = 0; i < size; i++) {
      xs.push(new Pair(new Leaf(round + i), new Leaf(round - i)));
    }
    if (round === 3) return () => xs.length + xs[0]!.left.value;
  }
}

export function returnsAClosureOverTheBatch(count: number): number {
  return makesAReader(bounded(count))();
}

// A pair of the batch is thrown out of the loop.
export function throwsAPairOut(count: number): number {
  const size = bounded(count);
  try {
    for (let round = 0; round < 4; round++) {
      const xs: Pair[] = [];
      for (let i = 0; i < size; i++) {
        xs.push(new Pair(new Leaf(round + i), new Leaf(round - i)));
      }
      if (round === 3) throw xs[1]!;
    }
  } catch (caught) {
    return (caught as Pair).right.value;
  }
  return -1;
}

// The batch is built across an await.
export async function awaitsInTheRound(count: number): Promise<number> {
  const size = bounded(count);
  let total = 0;
  for (let round = 0; round < 4; round++) {
    const xs: Pair[] = [];
    for (let i = 0; i < size; i++) {
      xs.push(new Pair(new Leaf(round + i), new Leaf(round - i)));
    }
    await Promise.resolve(round);
    total = (total + xs[0]!.left.value) | 0;
  }
  return total;
}

// A pair's leaf is replaced after it was made: the first leaf dies at once on
// the heap, and a region would keep it to the round's end.
export function replacesALeaf(count: number): number {
  const size = bounded(count);
  let total = 0;
  for (let round = 0; round < 4; round++) {
    const xs: Pair[] = [];
    for (let i = 0; i < size; i++) {
      const pair = new Pair(new Leaf(round + i), new Leaf(round - i));
      pair.left = new Leaf(i);
      xs.push(pair);
    }
    for (let i = 0; i < xs.length; i++) {
      total = (total + xs[i]!.left.value) | 0;
    }
  }
  return total;
}

// The batch is emptied as it is read: each popped pair dies at once on the
// heap.
export function popsTheBatch(count: number): number {
  const size = bounded(count);
  let total = 0;
  for (let round = 0; round < 4; round++) {
    const xs: Pair[] = [];
    for (let i = 0; i < size; i++) {
      xs.push(new Pair(new Leaf(round + i), new Leaf(round - i)));
    }
    while (xs.length > 0) {
      total = (total + xs.pop()!.left.value) | 0;
    }
  }
  return total;
}

// Each pair is read and dropped as it is made: the heap frees it at once.
export function dropsEachPair(count: number): number {
  const size = bounded(count);
  let total = 0;
  for (let round = 0; round < 4; round++) {
    for (let i = 0; i < size; i++) {
      const pair = new Pair(new Leaf(round + i), new Leaf(round - i));
      total = (total + pair.left.value + pair.right.value) | 0;
    }
  }
  return total;
}

// A pair of the batch holds a leaf made before the loop.
export function holdsAnOlderLeaf(count: number): number {
  const size = bounded(count);
  const shared = new Leaf(5);
  let total = 0;
  for (let round = 0; round < 4; round++) {
    const xs: Pair[] = [];
    for (let i = 0; i < size; i++) {
      xs.push(new Pair(shared, new Leaf(round - i)));
    }
    for (let i = 0; i < xs.length; i++) {
      total = (total + xs[i]!.left.value + xs[i]!.right.value) | 0;
    }
  }
  return total;
}

// The batch is built in a generator, across a yield: a suspended round would
// never reset.
function* roundsOf(size: number): Generator<number> {
  for (let round = 0; round < 4; round++) {
    const xs: Pair[] = [];
    for (let i = 0; i < size; i++) {
      xs.push(new Pair(new Leaf(round + i), new Leaf(round - i)));
    }
    yield xs.length + xs[0]!.left.value;
  }
}

export function yieldsEachRound(count: number): number {
  let total = 0;
  for (const value of roundsOf(bounded(count))) {
    total = (total + value) | 0;
  }
  return total;
}

// A comparator the runtime calls holds the round's pivot.
export function sortsAroundARoundPivot(count: number): number {
  const size = bounded(count);
  let total = 0;
  for (let round = 0; round < 4; round++) {
    const pivot = new Leaf(round);
    const xs: Pair[] = [];
    for (let i = 0; i < size; i++) {
      xs.push(new Pair(new Leaf(round + i), new Leaf(round - i)));
    }
    xs.sort((a, b) => Math.abs(a.left.value - pivot.value) - Math.abs(b.left.value - pivot.value));
    total = (total + xs[0]!.left.value) | 0;
  }
  return total;
}

// A promise reaction reads a pair of the batch after the round has ended. Its
// answer depends on when the caller runs reactions, so it is returned apart.
export function reactsAfterEachRound(count: number): number {
  const size = bounded(count);
  let total = 0;
  for (let round = 0; round < 4; round++) {
    const xs: Pair[] = [];
    for (let i = 0; i < size; i++) {
      xs.push(new Pair(new Leaf(round + i), new Leaf(round - i)));
    }
    const first = xs[0]!;
    void Promise.resolve(round).then(() => {
      reacted = (reacted + first.left.value) | 0;
    });
    total = (total + xs.length) | 0;
  }
  return total;
}

// What the reactions read, whenever the caller's loop has run them.
export function reactionsSeen(): number {
  return reacted;
}

// A builder whose loop owns its batches, its result read and dropped: the
// call is what a legacy call region would serve, and it must not, or the
// round's handle would be made inside that region. One owner per site.
function buildsAfterBatches(size: number): Leaf {
  let total = 0;
  for (let round = 0; round < 4; round++) {
    const xs: Pair[] = [];
    for (let i = 0; i < size; i++) {
      xs.push(new Pair(new Leaf(round + i), new Leaf(round - i)));
    }
    for (let i = 0; i < xs.length; i++) {
      total = (total + xs[i]!.left.value) | 0;
    }
  }
  return new Leaf(total);
}

export function readsAfterBatches(count: number): number {
  const leaf = buildsAfterBatches(bounded(count));
  return leaf.value;
}
