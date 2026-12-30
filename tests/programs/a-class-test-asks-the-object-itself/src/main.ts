// A class test on an object that is there reads its class from the object
// itself (`hir::class_tests`); one whose object may be missing, or whose value
// may be no object at all, still has to answer `false` for it. Every way null
// or undefined can stand beside such a test in ordinary code is here -- an
// optional chain, a narrowed union, an empty `Map` read, the end of a list, a
// field nothing has set, a `catch` before the assignment -- each next to the
// same test on an object that is there. A test that took "read through once"
// for "there from now on" crashes in `walk`, `reassigned` or `caught`.

interface Point {
  x: number;
  y: number;
}

class Flat {
  x: number;
  y: number;
  constructor(x: number, y: number) {
    this.x = x;
    this.y = y;
  }
}

// Holds `x` where `Point` does not, so a read through `Point` tests for it.
class Moved {
  tag = 7;
  x: number;
  y: number;
  constructor(x: number, y: number) {
    this.x = x;
    this.y = y;
  }
}

class MovedMore extends Moved {
  more = 5;
}

function points(seed: number): Point[] {
  return [new Flat(seed, 1), new Moved(seed + 1, 2), new MovedMore(seed + 2, 3), { x: seed + 3, y: 4 }];
}

function kind(p: Point | null | undefined): number {
  if (p instanceof MovedMore) return 3;
  if (p instanceof Moved) return 2;
  return p instanceof Flat ? 1 : 0;
}

// The subject: a field read and written through the interface in a loop.
export function through(seed: number): number {
  const all = points(seed | 0);
  let total = 0;
  for (let i = 0; i < 32; i++) {
    const p = all[i % 4]!;
    p.y = (p.y + p.x) & 0xffff;
    total = (total * 3 + p.y) | 0;
  }
  return total;
}

// Tested after a read through it, and as a subclass before its base.
export function afterARead(seed: number): string {
  let out = "";
  for (const p of points(seed | 0)) out += `${p.x}:${kind(p)} `;
  return out;
}

interface Slots {
  chained?: Point;
  maybe: Point | undefined;
  none: Point | null;
}

export function optionalChain(seed: number): number {
  const all = points(seed | 0);
  const slots: Slots = { maybe: seed > 5 ? all[1] : undefined, none: seed > 5 ? all[2]! : null };
  if (seed > 7) slots.chained = all[0]!;
  return (slots.chained?.x ?? 100) + (slots.maybe?.x ?? 200) + (slots.none?.x ?? 300);
}

export function missing(seed: number): number {
  const all = points(seed | 0);
  const held = new Map<number, Point>([[1, all[1]!], [2, all[2]!]]);
  const found = held.get(seed | 0);
  return kind(found) * 100 + kind(all.pop()) * 10 + kind(seed > 5 ? all[0] : null);
}

class Unset {
  point?: Moved;
  has(): boolean {
    return this.point instanceof Moved;
  }
}

export function unsetField(seed: number): number {
  const unset = new Unset();
  const before = unset.has();
  if (seed > 5) unset.point = new MovedMore(seed, 1);
  return (before ? 10 : 0) + (unset.has() ? 1 : 0);
}

class Step {
  value: number;
  next: Step | undefined;
  constructor(value: number, next: Step | undefined) {
    this.value = value;
    this.next = next;
  }
}

class Leap extends Step {}

// `at` is read through, then becomes the next one, which is missing at the end:
// the test at the top of the loop is of a new value every time.
export function walk(seed: number): number {
  let at: Step | undefined = new Step(seed, new Leap(2, new Step(3, new Leap(4, undefined))));
  let total = 0;
  for (let i = 0; i < 6; i++) {
    total = total * 2 + (at instanceof Leap ? 1 : 0);
    if (at === undefined) continue;
    total += at.value;
    at = at.next;
  }
  return total;
}

export function reassigned(seed: number): number {
  const all = points(seed | 0);
  let p: Point | undefined = all[1];
  let total = 0;
  for (let i = 0; i < 4; i++) {
    if (p) total += p.x;
    if (i === 1 || seed > 5) p = undefined;
    total = total * 10 + (p instanceof Moved ? 1 : 0);
  }
  return total;
}

function risky(seed: number): Moved {
  if (seed > 5) throw new RangeError("too far");
  return new Moved(seed, 1);
}

// The handler is reached before the assignment, and after the read.
export function caught(seed: number): number {
  let p: Moved | undefined;
  let total = 0;
  try {
    p = risky(seed);
    total += p.x;
    if (seed > 3) throw new RangeError("after the read");
  } catch {
    total += p instanceof Moved ? 1000 : 2000;
  }
  return total;
}

async function settle(seed: number): Promise<Moved> {
  if (seed > 5) throw new RangeError("too far");
  return new Moved(seed, 1);
}

export async function rejected(seed: number): Promise<number> {
  let p: Moved | undefined;
  try {
    p = await settle(seed);
    return p.x + (p instanceof MovedMore ? 1 : 0);
  } catch {
    return p instanceof Moved ? 1000 : 2000;
  }
}

// Erased operands: values with no class, and one of each class.
function classOf(value: unknown): number {
  return value instanceof Moved ? 2 : value instanceof Flat ? 1 : 0;
}

export function erased(seed: number): string {
  const all: unknown[] = [seed, "text", null, undefined, true, seed + 0.5, [1], new Flat(1, 2), new MovedMore(1, 2)];
  return all.map((value) => classOf(value)).join("");
}

// A call through a stored closure is a class test of the closure.
class Button {
  pressed: (by: number) => number;
  constructor(pressed: (by: number) => number) {
    this.pressed = pressed;
  }
}

export function closures(seed: number): number {
  let count = 0;
  const buttons = [new Button((by) => by + seed), new Button((by) => (count += by))];
  let total = 0;
  for (let i = 0; i < 6; i++) total = total * 2 + buttons[i % 2]!.pressed(i);
  return total + count;
}
