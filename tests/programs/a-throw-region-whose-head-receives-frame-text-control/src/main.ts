// Control for `a-throw-region-whose-head-receives-frame-text`: the message reads
// the frame-placed text as a live-in (`sa.length`) rather than through the
// head's parameter, which the outliner already keeps in `pick`.

function pick(a: number, b: number): number {
  const sa = String(a);
  const sb = String(b);
  let bad: string;
  if (a < 0) bad = sa;
  else if (b < 0) bad = sb;
  else return a + b;
  throw new TypeError("negative " + sa.length + " and more " + a * b);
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
