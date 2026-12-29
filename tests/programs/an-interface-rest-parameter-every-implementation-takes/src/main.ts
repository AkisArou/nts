// Every implementation of an interface method with a rest parameter takes the rest array, so a
// call through the interface reaches each with its arguments packed as it declares them. The
// control for `tests/refusals/an-interface-rest-parameter-implemented-without-one`, where
// `Quiet#step` takes none.

interface Stepper {
  step(...by: number[]): number;
}

class Quiet implements Stepper {
  step(...by: number[]): number {
    return by.length === 0 ? 7 : by[0];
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
