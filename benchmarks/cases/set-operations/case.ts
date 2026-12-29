// `union`, `intersection`, `difference` and `isSubsetOf` over sets of numbers
// and of strings that overlap by half.

const NUMBERS: Set<number>[] = [];
const WORDS: Set<string>[] = [];
for (let at = 0; at < 4; at++) {
  const numbers = new Set<number>();
  const words = new Set<string>();
  for (let i = 0; i < 64; i++) {
    numbers.add(at * 32 + i);
    words.add("word-" + (at * 32 + i));
  }
  NUMBERS.push(numbers);
  WORDS.push(words);
}

function over<T>(left: Set<T>, right: Set<T>): number {
  const both = left.intersection(right);
  return left.union(right).size * 3 + both.size * 5 + left.difference(right).size + (both.isSubsetOf(left) ? 1 : 0);
}

export function work(seed: number): number {
  let total = 0;
  for (let round = 0; round < 64; round++) {
    const at = (round + seed) & 3;
    total = (total + over(NUMBERS[at]!, NUMBERS[(at + 1) & 3]!)) | 0;
    total = (total + over(WORDS[at]!, WORDS[(at + 1) & 3]!)) | 0;
  }
  return total;
}

export const seed = 1;
