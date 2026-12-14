// The throw region's head receives `pick`'s frame-placed number text along the
// edge into it (`bad = sa`), as a block parameter rather than a live-in. The
// text is storage in `pick`'s frame, so the region stays in `pick`
// (`hir::cold_regions`); moved, the call into it handed the callee its
// caller's frame, and the verifier refused the program. The control reads the
// text as a live-in instead.

function pick(a: number, b: number): number {
  const sa = String(a);
  const sb = String(b);
  let bad: string;
  if (a < 0) bad = sa;
  else if (b < 0) bad = sb;
  else return a + b;
  throw new TypeError("negative " + bad + " and more " + a * b);
}

/** The sum over at most 100 pairs that never throw. */
export function total(n: number): number {
  let sum = 0;
  for (let i = 0; i < n && i < 100; i++) sum += pick(i, i + 1);
  return sum;
}

/** One pair, through the throw when either is negative. */
export function attempt(a: number, b: number): string {
  try {
    return String(pick(a, b));
  } catch (error) {
    return (error as Error).message;
  }
}
