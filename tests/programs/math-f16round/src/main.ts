// `Math.f16round`: the nearest half-precision float, rounded once, to even.
// Rounding to a `float` first would round 1 + 2^-11 + 2^-40 down to 1.

const EDGES = [
  0, -0, 5e-324, 2 ** -25, 2 ** -25 * (1 + 2 ** -52), 2 ** -24, 3 * 2 ** -25, 2 ** -14, 2 ** -14 - 2 ** -25,
  1 + 2 ** -11, 1 + 2 ** -11 + 2 ** -40, 1 + 3 * 2 ** -11, 0.1, 1 / 3, 65504, 65519.99999999999, 65520, 1e300,
  Infinity, NaN,
];

export function rounded(value: number): number {
  return Math.f16round(value);
}

export function scaled(value: number): number {
  let sum = 0;
  for (let shift = -26; shift < 17; shift++) {
    const half = Math.f16round(value * 2 ** shift);
    if (Number.isFinite(half)) sum = (sum * 3 + half) % 1048576;
  }
  return sum;
}

export function edge(at: number): number {
  const value = EDGES[(at >>> 0) % EDGES.length];
  return at < 0 ? -Math.f16round(value) : Math.f16round(-value);
}

/** The control: the same shape through `Math.fround`. */
export function single(value: number): number {
  return Math.fround(value);
}

for (const value of EDGES) console.log(Math.f16round(value), Object.is(Math.f16round(-value), -Math.f16round(value)));
