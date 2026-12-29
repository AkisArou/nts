// expect: a call through an interface method with a rest parameter, implemented by `Quiet#step` without one
//
// A call through `Stepper` packs its arguments into the rest array, and `Quiet#step` takes none:
// the slot's declaration came from one implementation's own parameters, so the call passed one
// argument more than the slot declared (invalid HIR), or, with a positional implementation
// first, the array arrived as its first argument. Refused by name until the slot has one
// calling convention every implementation adapts to. Node prints `16 18 22`.
//
// The control, `tests/programs/an-interface-rest-parameter-every-implementation-takes`, differs
// in one thing: `Quiet#step` takes the rest array too.

interface Stepper {
  step(...by: number[]): number;
}

class Quiet implements Stepper {
  step(): number {
    return 7;
  }
}

class Loud implements Stepper {
  step(...by: number[]): number {
    return (by.length === 0 ? 1 : by[0]) * 2;
  }
}

class Holder {
  a: Stepper = new Quiet();
  b: Stepper = new Loud();
}

export function stepped(n: number): number {
  const held = new Holder();
  return held.a.step() + held.a.step(n) + held.b.step(n) + held.b.step();
}
