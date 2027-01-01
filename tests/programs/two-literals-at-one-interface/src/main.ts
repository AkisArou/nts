// **Two object literals at one interface, each with a method reading `this`.**
//
// A literal's method is named after the type the literal is built at, so both of
// these were `T2#twice`: one name, two bodies. A closure in a field, which holds
// two plain methods apart, cannot read `this`. So each literal is laid out at its
// own type with its own row, and the call chooses by the object.
//
// `oneLiteral` is the control: a single literal at the interface.

interface T2 {
  v: number;
  twice(): number;
}

export function oneLiteral(n: number): number {
  const a: T2 = {
    v: n,
    twice(): number {
      return this.v * 2;
    },
  };
  return a.twice();
}

export function twoLiterals(n: number): number {
  const a: T2 = {
    v: n,
    twice(): number {
      return this.v * 2;
    },
  };
  const b: T2 = {
    v: 1,
    twice(): number {
      return this.v * 3;
    },
  };
  return a.twice() * 10 + b.twice();
}
