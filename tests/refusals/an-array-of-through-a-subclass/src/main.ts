// expect: NTS1001 `Numbers`, a class used as a value is not supported by this lowering yet
// The subclass changes the constructor Array.of uses. fromArray is the control.

export function fromSubclass(n: number): boolean {
  class Numbers extends Array<number> {}
  return Numbers.of(n) instanceof Numbers;
}

export function fromArray(n: number): number {
  return Array.of(n).length;
}
