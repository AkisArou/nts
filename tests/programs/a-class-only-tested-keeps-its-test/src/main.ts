// A class `instanceof` tests and nothing makes. Its descriptor is what the
// test compares against, so the test stays and answers false; its methods
// have no instance to run on and can go.
//
// `Made` is the control: the same shape, made, so the test answers true and
// its method runs.

class Animal {
  sound(n: number): number {
    return n;
  }
}

class Never extends Animal {
  override sound(n: number): number {
    return n * 1000;
  }
}

class Made extends Animal {
  override sound(n: number): number {
    return n * 10;
  }
}

function pick(n: number): Animal {
  return n > 3 ? new Made() : new Animal();
}

export function testedAndNeverMade(n: number): number {
  const a = pick(n);
  return (a instanceof Never ? 1 : 0) + a.sound(n);
}

export function testedAndMade(n: number): number {
  const a = pick(n);
  return (a instanceof Made ? 1 : 0) + a.sound(n);
}
