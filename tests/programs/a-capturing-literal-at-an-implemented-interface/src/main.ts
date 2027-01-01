// **A capturing literal at an interface that a class implements.**
//
// A capturing method is a closure in a field where only literals can be the
// interface. `Fixed` has a table and no such field, so reading a `Fixed` as a
// `Reader` with the field would read something else. The literal is laid out at
// its own type instead: its row runs its closure, and `Fixed` keeps its own.

interface Reader {
  read(): number;
}

class Fixed implements Reader {
  read(): number {
    return 5;
  }
}

/** The control: the class through the interface, which must keep working. */
export function throughTheClass(n: number): number {
  const f: Reader = new Fixed();
  return f.read() + (n - n);
}

/** The literal, which captures. */
export function throughTheLiteral(n: number): number {
  const base = n * 2;
  const r: Reader = {
    read(): number {
      return base + 1;
    },
  };
  return r.read();
}
