// Two maps and a fold over 4096 elements: one of floats, one of integers that
// wrap at the element's width.
const FLOATS = new Float32Array(4096);
const SHORTS = new Int16Array(4096);
for (let i = 0; i < 4096; i++) {
  FLOATS[i] = i * 0.25;
  SHORTS[i] = i * 7;
}

export function work(n: number): number {
  n = (n & 3) + 8;
  let total = 0;
  for (let round = 0; round < n; round++) {
    const scaled = FLOATS.map(x => x * 0.5 + round);
    const wrapped = SHORTS.map(x => x * 5 + round);
    total += scaled.reduce((sum, x) => sum + x, 0);
    total += wrapped.reduce((sum, x) => (sum + x) | 0, 0);
  }
  return total;
}

export const seed = 0;
