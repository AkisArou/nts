// backend: llvm
// run: check
//
// A hole in a `string[]` grown by `length` reads as `undefined` in
// JavaScript, which its type says it cannot be. The lowering has already
// folded the read's uses on that word, so the read stops by name instead of
// answering (docs/foundations/objects.md#holes); it is to give `undefined`
// once a read may be undefined despite its type, the change that also turns
// an out-of-range read into `undefined` (#1742).
//
// The control, `readsOnlyFilledSlots`, differs in one thing: it reads the
// slots the program wrote and never the hole, and agrees with node.

function grown(n: number): string[] {
  const xs: string[] = ["a", "b"];
  xs.length = 4;
  xs[3] = "d" + n;
  return xs;
}

export function readsOnlyFilledSlots(n: number): string {
  const xs = grown(n);
  return `${xs.length} ${xs[0]} ${xs[1]} ${xs[3]}`;
}

export function readsTheHole(n: number): string {
  const xs = grown(n);
  const hole = xs[2];
  return `${xs.length} ${hole}`;
}
