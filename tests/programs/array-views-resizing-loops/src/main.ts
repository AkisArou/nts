// Loops that index an array whose storage may move inside them, so no view
// of its storage may be made before the loop (`hir::array_storage`). Each
// one has `array-views`' shape: the header reads the array's slot and its
// length, so the array is proved there on entry, and the loop stores, so a
// view would pay. Each differs from it in one thing that may move the
// storage or change which array the slot holds:
//
// - `grow` appends in the loop, which reallocates once the capacity runs out;
// - `appendByIndex` appends by storing one past the end, with no call, to an
//   array it holds in a local;
// - `growThroughCall` appends in a method the loop calls;
// - `shrink` removes the last element;
// - `replace` stores a new array into the slot;
// - `throughClosure` calls a closure, whose body nothing here can see;
// - `suspended` awaits, after which other code has run (its loop is in
//   `suspended__resume`, the function every resumption runs);
// - `growLiteral` writes an array literal in place, the path that makes a
//   literal's storage writable, and appends to it.
//
// A view made in any of them would index freed or stale storage: under
// reference counting with poisoned frees the answers differ from node's.

// expect-ir: c llvm: elements in loops of grow are not viewed
// expect-ir: c llvm: elements in loops of appendByIndex are not viewed
// expect-ir: c llvm: elements in loops of growThroughCall are not viewed
// expect-ir: c llvm: elements in loops of shrink are not viewed
// expect-ir: c llvm: elements in loops of replace are not viewed
// expect-ir: c llvm: elements in loops of throughClosure are not viewed
// expect-ir: c llvm: elements in loops of suspended__resume are not viewed
// expect-ir: c llvm: elements in loops of growLiteral are not viewed

class Bag {
  items: number[];
  total = 0;

  constructor(seed: number) {
    this.items = [seed, seed + 1];
  }

  add(value: number): void {
    this.items.push(value);
  }
}

function grow(bag: Bag, limit: number): number {
  for (let i = 0; i < bag.items.length; i += 1) {
    bag.total += bag.items[i];
    if (i < limit) {
      bag.items.push(bag.items[i] + i);
    }
  }
  return bag.total + bag.items.length;
}

function appendByIndex(bag: Bag, limit: number): number {
  const xs = bag.items;
  for (let i = 0; i < xs.length; i += 1) {
    bag.total += xs[i];
    if (i < limit) {
      xs[xs.length] = xs[i] + i;
    }
  }
  return bag.total + xs.length;
}

function growThroughCall(bag: Bag, limit: number): number {
  for (let i = 0; i < bag.items.length; i += 1) {
    bag.total += bag.items[i];
    if (i < limit) {
      bag.add(bag.items[i] * 2);
    }
  }
  return bag.total + bag.items.length;
}

function shrink(bag: Bag, limit: number): number {
  for (let i = 0; i < bag.items.length; i += 1) {
    bag.total += bag.items[i];
    if (i < limit && bag.items.length > 1) {
      bag.items.pop();
    }
  }
  return bag.total + bag.items.length;
}

function replace(bag: Bag, limit: number): number {
  for (let i = 0; i < bag.items.length; i += 1) {
    bag.total += bag.items[i];
    if (i < limit) {
      bag.items = [i, i + 1, i + 2, i + 3, bag.total];
    }
  }
  return bag.total + bag.items.length;
}

function throughClosure(bag: Bag, limit: number, step: (bag: Bag, at: number) => void): number {
  for (let i = 0; i < bag.items.length; i += 1) {
    bag.total += bag.items[i];
    if (i < limit) {
      step(bag, i);
    }
  }
  return bag.total + bag.items.length;
}

async function suspended(bag: Bag, limit: number): Promise<number> {
  for (let i = 0; i < bag.items.length; i += 1) {
    bag.total += bag.items[i];
    if (i < limit) {
      bag.total += await Promise.resolve(i);
    }
  }
  return bag.total + bag.items.length;
}

function growLiteral(total: Bag, seed: number, limit: number): number {
  const xs = [1, 2, 3, 4];
  for (let i = 0; i < xs.length; i += 1) {
    xs[i] = xs[i] * seed + i;
    total.total += xs[i];
    if (i < limit) {
      xs.push(xs[i] - i);
    }
  }
  return total.total + xs.length + xs[xs.length - 1];
}

function bounded(limit: number): number {
  return limit >= 0 && limit < 40 ? Math.floor(limit) : 37;
}

export function grown(seed: number, limit: number): number {
  return grow(new Bag(seed), bounded(limit));
}

export function appendedByIndex(seed: number, limit: number): number {
  return appendByIndex(new Bag(seed), bounded(limit));
}

export function grownThroughCall(seed: number, limit: number): number {
  return growThroughCall(new Bag(seed), bounded(limit));
}

export function shrunk(seed: number, limit: number): number {
  const bag = new Bag(seed);
  for (let i = 0; i < 12; i += 1) {
    bag.add(seed * i);
  }
  return shrink(bag, bounded(limit));
}

export function replaced(seed: number, limit: number): number {
  return replace(new Bag(seed), bounded(limit));
}

export function closureGrown(seed: number, limit: number): number {
  return throughClosure(new Bag(seed), bounded(limit), (bag, at) => {
    bag.items.push(at);
  });
}

export async function suspendedGrowth(seed: number, limit: number): Promise<number> {
  const bag = new Bag(seed);
  const done = suspended(bag, bounded(limit));
  bag.items.push(seed, seed, seed);
  return done;
}

export function literalGrown(seed: number, limit: number): number {
  return growLiteral(new Bag(seed), seed, bounded(limit));
}
