// expect: NTS1001 a static member of a class that may be missing, asserted inside an optional chain
//
// The `!` says the class is there and the `?.` skips where it is not, so the
// checker's type for the chain has no undefined to give. The control asks.
class Lamp {
  static kind(): string {
    return "lamp";
  }
}
function maybe(n: number): typeof Lamp | undefined {
  return n > 1 ? Lamp : undefined;
}

export function asserted(n: number): string {
  return String(maybe(n)!?.kind());
}

export function asked(n: number): string {
  return String(maybe(n)?.kind());
}
