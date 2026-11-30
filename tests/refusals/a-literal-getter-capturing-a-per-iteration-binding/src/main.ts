// expect: NTS1001 `i`, a name from an enclosing scope
//
// Each iteration needs fresh binding storage (#1277). The unused getter's
// refusal leaves the literal's allocation and data reads available.
export function loopData(n: number): number {
  let total = 0;
  for (let i = 0; i < (n & 7); ++i) {
    const b = { marker: 2, get value(): number { return ++i; } };
    total += b.marker;
  }
  return total;
}
