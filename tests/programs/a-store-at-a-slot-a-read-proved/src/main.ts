// A checked element read returns only with an element: out of range it stops
// rather than answering `undefined`. So a later access of the same slot needs
// no check, and a store there cannot grow the array, until something that can
// shorten the array runs in between (`bounds::read_slots`).
//
// `bump` and the towers class are the shapes the proof is for. Every other
// `bump*` differs from `bump` in one thing that must keep its store checked,
// and `compiler/core/tests/read_proven_slots.rs` holds each to that. Every
// index reaches its function through `indexOf`, which no interval bounds, so
// only the read can prove the store.

function bump(xs: number[], at: number): number {
  const seen = xs[at];
  xs[at] = seen + 1;
  return seen;
}

// A `pop` between the read and the store: the slot the read proved may be
// past the end again, and the store grows the array back.
function bumpAcrossAPop(xs: number[], at: number): number {
  const seen = xs[at];
  xs.pop();
  xs[at] = seen + 1;
  return seen;
}

// A length set between them shortens the array the same way.
function bumpAcrossALengthSet(xs: number[], at: number): number {
  const seen = xs[at];
  xs.length = at;
  xs[at] = seen + 1;
  return seen;
}

// And through an alias, which names another value for the same array.
function bumpAcrossAnAlias(xs: number[], at: number): number {
  const alias = xs;
  const seen = xs[at];
  alias.length = at;
  xs[at] = seen + 1;
  return seen;
}

// A call that shortens it from inside.
function shorten(xs: number[]): void {
  xs.pop();
}

function bumpAcrossACall(xs: number[], at: number): number {
  const seen = xs[at];
  shorten(xs);
  xs[at] = seen + 1;
  return seen;
}

// Another slot: the read proves `at`, not `at + 1`.
function bumpTheNextSlot(xs: number[], at: number): number {
  const seen = xs[at];
  xs[at + 1] = seen + 1;
  return seen;
}

// A handler reached before the read: the store in it has no read behind it.
function bumpInACatch(xs: number[], at: number): number {
  let seen = -1;
  try {
    if (at === xs.length - 1) {
      throw new Error("the last slot");
    }
    seen = xs[at];
  } catch {
    xs[at + 1] = seen;
  }
  return seen;
}

// A slot that can answer `undefined` out of range proves nothing by reading
// it: the store may be one past the end.
function bumpAnOptionalSlot(xs: (number | undefined)[], at: number): number {
  const seen = xs[at];
  xs[at] = (seen ?? 100) + 1;
  return seen ?? -1;
}

// A suspension between them: anything may run while the function waits.
async function bumpAcrossAnAwait(xs: number[], at: number): Promise<number> {
  const seen = xs[at];
  await Promise.resolve(0);
  xs[at] = seen + 1;
  return seen;
}

function* bumpAcrossAYield(xs: number[], at: number): Generator<number> {
  const seen = xs[at];
  yield seen;
  xs[at] = seen + 1;
}

function sample(): number[] {
  return [3, 1, 4, 1, 5];
}

function slot(xs: number[], n: number): number {
  return xs.indexOf(xs[(n & 3) + 1]);
}

function answer(xs: number[], seen: number): number {
  let total = xs.length * 1000 + seen;
  for (let i = 0; i < xs.length; i += 1) {
    total = total * 7 + xs[i];
  }
  return total % 1000003;
}

export function readThenStore(n: number): number {
  const xs = sample();
  return answer(xs, bump(xs, slot(xs, n)));
}

export function readPopStore(n: number): number {
  const xs = sample();
  return answer(xs, bumpAcrossAPop(xs, slot(xs, n)));
}

export function readLengthSetStore(n: number): number {
  const xs = sample();
  return answer(xs, bumpAcrossALengthSet(xs, slot(xs, n)));
}

export function readAliasShortenedStore(n: number): number {
  const xs = sample();
  return answer(xs, bumpAcrossAnAlias(xs, slot(xs, n)));
}

export function readCallStore(n: number): number {
  const xs = sample();
  return answer(xs, bumpAcrossACall(xs, slot(xs, n)));
}

export function readStoreTheNextSlot(n: number): number {
  const xs = sample();
  return answer(xs, bumpTheNextSlot(xs, slot(xs, n)));
}

export function readInATryStoreInTheCatch(n: number): number {
  const xs = sample();
  const at = xs.indexOf(xs[(n & 3) + 1]);
  return answer(xs, bumpInACatch(xs, at === 2 ? xs.length - 1 : at));
}

export function readAnOptionalSlotThenStore(n: number): number {
  const xs: (number | undefined)[] = [3, 1, 4, 1, 5];
  const at = (n & 1) === 0 ? 2 : xs.length;
  const seen = bumpAnOptionalSlot(xs, at);
  return xs.length * 1000 + seen * 10 + (xs[at] ?? 0);
}

export async function readAwaitStore(n: number): Promise<number> {
  const xs = sample();
  const seen = await bumpAcrossAnAwait(xs, slot(xs, n));
  return answer(xs, seen);
}

export function readYieldStore(n: number): number {
  const xs = sample();
  let seen = 0;
  for (const value of bumpAcrossAYield(xs, slot(xs, n))) {
    seen += value;
    xs.pop();
  }
  return answer(xs, seen);
}

// The towers shape: the pile index reaches each store through recursion, and
// only the read before the store proves its slot exists.
class Disk {
  readonly size: number;
  next: Disk | null;

  constructor(size: number) {
    this.size = size;
    this.next = null;
  }
}

class Towers {
  piles: (Disk | null)[];
  moves: number;

  constructor() {
    this.piles = new Array(3).fill(null);
    this.moves = 0;
  }

  push(disk: Disk, pile: number): void {
    const top = this.piles[pile];
    if (top !== null && disk.size >= top.size) {
      throw new Error("a big disk on a smaller one");
    }
    disk.next = top;
    this.piles[pile] = disk;
  }

  pop(pile: number): Disk {
    const top = this.piles[pile];
    if (top === null) {
      throw new Error("an empty pile");
    }
    this.piles[pile] = top.next;
    top.next = null;
    return top;
  }

  move(disks: number, from: number, to: number): void {
    if (disks === 1) {
      this.push(this.pop(from), to);
      this.moves += 1;
      return;
    }
    const other = 3 - from - to;
    this.move(disks - 1, from, other);
    this.move(1, from, to);
    this.move(disks - 1, other, to);
  }
}

export function towers(n: number): number {
  const disks = (n & 7) + 1;
  const game = new Towers();
  for (let size = disks; size > 0; size -= 1) {
    game.push(new Disk(size), 0);
  }
  game.move(disks, 0, 1);
  return game.moves * 10 + game.piles.length;
}

// Through a field: two reads of `this.items` name one array while nothing
// writes that field, so the store after the read is proven as `bump`'s is.
class Box {
  items: number[];

  constructor(items: number[]) {
    this.items = items;
  }

  bump(at: number): number {
    const seen = this.items[at];
    this.items[at] = seen + 1;
    return seen;
  }

  // A write of another field between them leaves `items` as it was.
  bumpAcrossAnotherField(other: Labelled, at: number): number {
    const seen = this.items[at];
    other.label = seen;
    this.items[at] = seen + 1;
    return seen;
  }

  // A write of `items` through a subclass, which may be this very object:
  // the second read may load a shorter array than the first proved a slot
  // of, and the store may append to it.
  bumpAcrossASubclassWrite(sub: Labelled, shorter: number[], at: number): number {
    const seen = this.items[at];
    sub.items = shorter;
    this.items[at] = seen + 1;
    return seen;
  }
}

class Labelled extends Box {
  label: number;

  constructor(items: number[]) {
    super(items);
    this.label = 0;
  }
}

export function readThroughAFieldStore(n: number): number {
  const box = new Box(sample());
  return answer(box.items, box.bump(slot(box.items, n)));
}

export function readAnotherFieldWriteStore(n: number): number {
  const box = new Labelled(sample());
  const seen = box.bumpAcrossAnotherField(box, slot(box.items, n));
  return answer(box.items, seen) + box.label;
}

export function readSubclassWriteStore(n: number): number {
  const box = new Labelled(sample());
  const at = slot(box.items, n);
  const seen = box.bumpAcrossASubclassWrite(box, box.items.slice(0, at), at);
  return answer(box.items, seen);
}

// Around a loop: each iteration's read proves its own slot for the store
// after it, and only that one.
function bumpEach(xs: number[], at: number, count: number): number {
  let i = at;
  let total = 0;
  for (let k = 0; k < count; k += 1) {
    const seen = xs[i];
    xs[i] = seen + 1;
    total += seen;
    i += 1;
  }
  return total;
}

// The index moves on before the store: the read proved the slot it left.
function bumpEachNext(xs: number[], at: number, count: number): number {
  let i = at;
  let total = 0;
  for (let k = 0; k < count; k += 1) {
    const seen = xs[i];
    i += 1;
    xs[i] = seen + 1;
    total += seen;
  }
  return total;
}

export function loopReadStore(n: number): number {
  const xs = sample();
  const at = slot(xs, n);
  return answer(xs, bumpEach(xs, at, xs.length - at));
}

export function loopReadNextStore(n: number): number {
  const xs = sample();
  const at = slot(xs, n);
  return answer(xs, bumpEachNext(xs, at, xs.length - at));
}

// After a join: proven where every arm read the slot, and not where one arm
// did not.
function bumpAfterBothArmsRead(xs: number[], at: number, twice: boolean): number {
  let seen: number;
  if (twice) {
    seen = xs[at] * 2;
  } else {
    seen = xs[at];
  }
  xs[at] = seen + 1;
  return seen;
}

function bumpAfterOneArmRead(xs: number[], at: number, read: boolean): number {
  let seen = -1;
  if (read) {
    seen = xs[at];
  }
  xs[at] = seen + 1;
  return seen;
}

export function joinBothArmsStore(n: number): number {
  const xs = sample();
  return answer(xs, bumpAfterBothArmsRead(xs, slot(xs, n), (n & 4) === 0));
}

export function joinOneArmStore(n: number): number {
  const xs = sample();
  const read = (n & 4) === 0;
  return answer(xs, bumpAfterOneArmRead(xs, read ? slot(xs, n) : xs.length, read));
}
