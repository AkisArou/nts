// expect: NTS1001 a class decorator is not supported by this lowering yet
// Control: remove `@doubled`. The undecorated method returns 5.
function doubled(target: () => number): () => number {
  return function (): number {
    return target() * 2;
  };
}

class Thing {
  @doubled
  value(): number {
    return 5;
  }
}

export function decorated(n: number): number {
  return new Thing().value() + (n & 7);
}
