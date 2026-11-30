// expect: NTS1001 `n`, a name from an enclosing scope
//
// Both arms share the public data layout. The capturing getter needs its
// own concrete supplier layout (#1266).
export function conditionalData(n: number): number {
  const a = { marker: 4, get value(): number { return n; } };
  const b = { marker: 5, get value(): number { return 7; } };
  const x = n ? a : b;
  return x.marker;
}
