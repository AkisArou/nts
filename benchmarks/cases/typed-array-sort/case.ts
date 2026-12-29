// Three default sorts of 4096 scrambled elements, each of a fresh copy:
// integers, unsigned integers above 2 ** 31, and doubles of both signs.
const INTS = new Int32Array(4096);
const WORDS = new Uint32Array(4096);
const DOUBLES = new Float64Array(4096);
let state = 1;
for (let i = 0; i < 4096; i++) {
  state = (Math.imul(state, 1103515245) + 12345) | 0;
  INTS[i] = state;
  WORDS[i] = state;
  DOUBLES[i] = state / 1024;
}

export function work(n: number): number {
  n = (n & 3) + 2;
  let total = 0;
  for (let round = 0; round < n; round++) {
    const ints = INTS.toSorted();
    const words = WORDS.toSorted();
    const doubles = DOUBLES.toSorted();
    for (let i = round; i < 4096; i += 64) {
      total += ints[i]! + words[i]! + doubles[i]!;
    }
  }
  return total;
}

export const seed = 0;
