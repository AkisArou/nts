// A fixture for asserting that frame placement **did something**.
//
// An object that outlives nothing can live in the caller's frame instead of the
// heap. A compiler that stopped doing it would emit a correct program that
// allocates on every call — and every correctness test in the repository would
// go on passing, which is the shape a dead cache had here on the same day.
//
// The observable is in the prepared HIR: `object.new frame` against
// `object.new heap`. The second arm is what makes the first mean something —
// a pass that framed *everything* would be wrong, and would pass an assertion
// that only looked at `stays`.
//
// The framed objects are each handed to `sum`, which only reads them. An
// object whose every use is one of its own fields is not placed at all any
// more -- `hir::scalarize` makes its fields values -- so an object that is
// only read in place would leave this fixture nothing to place; one that a
// call reads is still an object, and still outlives nothing.

class Point {
  x: number;
  y: number;

  constructor(x: number, y: number) {
    this.x = x;
    this.y = y;
  }
}

// Already holding an object before the first case runs. `rc.sh` measures what
// is live after the first case and again at the end and calls the growth a
// leak, which it cannot distinguish from state the program still needs — so an
// escape target that *accumulates* reads as 58 objects never given back. A slot
// that is overwritten keeps the escape and keeps the live set constant.
let kept: Point = new Point(0, 0);

/** Reads the slot, so a store to it is one the program can observe: a slot
 *  nothing reads keeps no store, and an object stored only there escapes
 *  nowhere. */
export function keptX(): number {
  return kept.x;
}

function sum(p: Point): number {
  return p.x + p.y;
}

/** Nothing outlives the call, so the allocation belongs in the frame. */
export function stays(n: number): number {
  const p = new Point(n, n + 1);
  return sum(p);
}

/** Escapes into a module-level slot, so it must stay on the heap. Returns a
 *  number rather than the object so the differential can compare it. */
export function escapesToAGlobal(n: number): number {
  const p = new Point(n, n + 1);
  kept = p;
  return p.x;
}

function make(n: number): Point {
  return new Point(n, n * 2);
}

/** Returned from a callee and *still* framed, because `make` is inlined first.
 *  Here to record that the placement is decided after inlining rather than at
 *  the syntactic boundary — it reads like an escape and is not one. */
export function escapesByReturn(n: number): number {
  const p = make(n);
  return p.y;
}

/** Two allocations in one function, one of each kind. */
export function bothInOne(n: number): number {
  const a = new Point(n, 1);
  const b = new Point(n, 2);
  kept = b;
  return sum(a) + b.y;
}
