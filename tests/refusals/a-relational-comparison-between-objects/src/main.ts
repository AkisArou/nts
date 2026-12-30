// expect: nothing refused -- FIXED, kept as a guard
//
// A relational comparison converts each object with the number hint.
// When both methods return objects, the comparison throws a TypeError.
// The related program a-comparison-through-valueof checks the successful
// fallback from valueOf to toString.
//
// # Three controls, all of which compile
//
//     numbers            compared, and always were
//     strings            compared, and always were
//     explicitTag        the same comparison through a member it could call
//
// The last is the one that matters: it is the program the author would write
// instead, so if it ever stops working the refusal has spread beyond its
// subject.

class Opaque {
  tag: number;
  constructor(t: number) {
    this.tag = t;
  }
}

class Hollow {
  valueOf(): object {
    return {};
  }
  toString(): object {
    return {};
  }
}

/** Under test: both members answer objects, which is node's `TypeError`. */
export function bothObjects(n: number): number {
  const a = new Hollow();
  return (a > new Hollow() ? 1 : 0) + (n & 0) + 1;
}

/** Control: numbers compare, and always did. */
export function numbers(n: number): number {
  return ((n & 7) > 3 ? 10 : 0) + ((n & 7) <= 3 ? 1 : 0);
}

/** Control: strings compare, and always did. */
export function strings(n: number): number {
  const s = (n & 1) === 0 ? "a" : "z";
  return (s < "m" ? 10 : 0) + (s >= "a" ? 1 : 0);
}

/** Control: the same comparison written through a member it could call. */
export function explicitTag(n: number): number {
  const a = new Opaque(n & 7);
  return (a.tag > 3 ? 10 : 0) + 1;
}
